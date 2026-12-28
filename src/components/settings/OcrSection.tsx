import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Check,
  Cpu,
  Download,
  HardDrive,
  Loader2,
  Power,
  RefreshCw,
  ScanText,
  ShieldCheck,
  Sparkles,
  Timer,
  Trash2,
  AlertCircle,
} from "lucide-react";
import type {
  AppInfo,
  InstalledRuntimePackage,
  LukitConfig,
  OcrCapabilities,
  OcrConfig,
  OcrProviderMode,
  RuntimeInstallProgressEvent,
  RuntimePackageSpec,
  RuntimesManifestDocument,
} from "../../types/config";
import {
  SegmentedControl,
  SettingsCard,
  WinToggleSwitch,
} from "./FluentControls";

const DEFAULT_OCR_CONFIG: OcrConfig = {
  provider: "auto",
  modelId: "pp-ocrv5-zh-en-mobile",
  idleTimeoutSeconds: 90,
  skipCls: true,
};

const PROVIDER_OPTIONS: Array<{ value: OcrProviderMode; label: string }> = [
  { value: "auto", label: "自动（推荐）" },
  { value: "rapidocr", label: "高精度 RapidOCR" },
  { value: "system", label: "系统原生" },
];

const IDLE_TIMEOUT_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 0, label: "立即释放" },
  { value: 30, label: "30 秒" },
  { value: 90, label: "90 秒" },
  { value: 300, label: "5 分钟" },
];

function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function calcPackageSizeBytes(pkg: RuntimePackageSpec): number {
  return pkg.files.reduce((sum, f) => sum + (f.sizeBytes ?? 0), 0);
}

function phaseLabel(phase: string): string {
  switch (phase) {
    case "downloading":
      return "正在下载";
    case "verifying":
      return "SHA-256 校验中";
    case "extracting":
      return "正在解压安装";
    case "done":
      return "安装完成";
    default:
      return "处理中";
  }
}

function matchesPlatform(
  pkg: RuntimePackageSpec,
  os?: string,
  arch?: string
): boolean {
  const normOs = (os || "").toLowerCase();
  const normArch = (arch || "").toLowerCase();
  const osOk =
    !pkg.platforms ||
    pkg.platforms.length === 0 ||
    !normOs ||
    pkg.platforms.some((p) => p.trim().toLowerCase() === normOs);
  const archOk =
    !pkg.arches ||
    pkg.arches.length === 0 ||
    !normArch ||
    pkg.arches.some((a) => a.trim().toLowerCase() === normArch);
  return osOk && archOk;
}

export interface OcrSectionProps {
  config: LukitConfig;
  appInfo: AppInfo | null;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
}

export const OcrSection: React.FC<OcrSectionProps> = ({
  config,
  appInfo,
  onUpdateConfig,
}) => {
  const ocrCfg: OcrConfig = useMemo(
    () => ({
      provider: config.ocr?.provider ?? DEFAULT_OCR_CONFIG.provider,
      modelId: config.ocr?.modelId || DEFAULT_OCR_CONFIG.modelId,
      idleTimeoutSeconds:
        typeof config.ocr?.idleTimeoutSeconds === "number"
          ? config.ocr.idleTimeoutSeconds
          : DEFAULT_OCR_CONFIG.idleTimeoutSeconds,
      skipCls:
        typeof config.ocr?.skipCls === "boolean"
          ? config.ocr.skipCls
          : DEFAULT_OCR_CONFIG.skipCls,
    }),
    [config.ocr]
  );

  const [capabilities, setCapabilities] = useState<OcrCapabilities | null>(null);
  const [manifest, setManifest] = useState<RuntimesManifestDocument | null>(null);
  const [installedList, setInstalledList] = useState<InstalledRuntimePackage[]>([]);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [manifestError, setManifestError] = useState<string | null>(null);

  const [installingId, setInstallingId] = useState<string | null>(null);
  const [batchInstalling, setBatchInstalling] = useState(false);
  const [progress, setProgress] = useState<RuntimeInstallProgressEvent | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [confirmRemoveKey, setConfirmRemoveKey] = useState<string | null>(null);
  const [removingKey, setRemovingKey] = useState<string | null>(null);
  const [stoppingSidecar, setStoppingSidecar] = useState(false);

  const refreshState = useCallback(async (forceRefresh = false) => {
    if (forceRefresh) {
      setRefreshing(true);
    } else {
      setLoading(true);
    }
    setManifestError(null);

    try {
      const [caps, installed] = await Promise.all([
        invoke<OcrCapabilities>("get_ocr_capabilities"),
        invoke<InstalledRuntimePackage[]>("list_installed_runtimes", {
          category: null,
        }),
      ]);
      setCapabilities(caps);
      setInstalledList(installed);
    } catch {
      // 忽略单次状态读取异常
    }

    try {
      const doc = await invoke<RuntimesManifestDocument>("fetch_runtimes_manifest", {
        forceRefresh,
      });
      setManifest(doc);
    } catch (err) {
      setManifestError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
      setRefreshing(false);
    }
  }, []);

  useEffect(() => {
    void refreshState(false);
  }, [refreshState]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen<RuntimeInstallProgressEvent>("lukit://runtime-install-progress", (e) => {
      setProgress(e.payload);
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  useEffect(() => {
    if (!actionNotice) return;
    const t = window.setTimeout(() => setActionNotice(null), 3200);
    return () => window.clearTimeout(t);
  }, [actionNotice]);

  const updateOcrConfig = useCallback(
    async (patch: Partial<OcrConfig>) => {
      const next: LukitConfig = {
        ...config,
        ocr: { ...ocrCfg, ...patch },
      };
      await onUpdateConfig(next);
      try {
        const caps = await invoke<OcrCapabilities>("get_ocr_capabilities");
        setCapabilities(caps);
      } catch {
        // ignore
      }
    },
    [config, ocrCfg, onUpdateConfig]
  );

  const installedByKey = useMemo(() => {
    const map = new Map<string, InstalledRuntimePackage>();
    for (const item of installedList) {
      map.set(`${item.category}:${item.id}`, item);
    }
    return map;
  }, [installedList]);

  const platformPackages = useMemo(() => {
    const raw = manifest?.packages ?? [];
    return raw.filter((pkg) => matchesPlatform(pkg, appInfo?.os, appInfo?.arch));
  }, [manifest, appInfo?.os, appInfo?.arch]);

  const runtimePackages = useMemo(
    () => platformPackages.filter((p) => p.category === "ocr-runtime"),
    [platformPackages]
  );
  const modelPackages = useMemo(
    () => platformPackages.filter((p) => p.category === "ocr-model"),
    [platformPackages]
  );

  // 兼容离线场景：已安装但清单中不存在的本地包也展示出来支持切换与卸载
  const extraInstalledRuntimes = useMemo(
    () =>
      installedList.filter(
        (i) =>
          i.category === "ocr-runtime" &&
          !runtimePackages.some((p) => p.id === i.id)
      ),
    [installedList, runtimePackages]
  );
  const extraInstalledModels = useMemo(
    () =>
      installedList.filter(
        (i) =>
          i.category === "ocr-model" &&
          !modelPackages.some((p) => p.id === i.id)
      ),
    [installedList, modelPackages]
  );

  const hasAnyRuntimeInstalled = installedList.some(
    (i) => i.category === "ocr-runtime"
  );
  const hasAnyModelInstalled = installedList.some(
    (i) => i.category === "ocr-model"
  );

  const recommendedRuntime = runtimePackages[0] ?? null;
  const recommendedModel =
    modelPackages.find((p) => p.id === ocrCfg.modelId) ??
    modelPackages[0] ??
    null;

  const canQuickInstall =
    (!hasAnyRuntimeInstalled || !hasAnyModelInstalled) &&
    Boolean(recommendedRuntime && recommendedModel);

  const installSinglePackage = useCallback(
    async (pkg: RuntimePackageSpec) => {
      setActionError(null);
      setInstallingId(`${pkg.category}:${pkg.id}`);
      setProgress({
        packageId: pkg.id,
        category: pkg.category,
        fileName: pkg.files[0]?.name ?? pkg.id,
        fileIndex: 0,
        totalFiles: pkg.files.length || 1,
        downloaded: 0,
        total: calcPackageSizeBytes(pkg) || null,
        percent: 0,
        phase: "downloading",
      });
      try {
        await invoke<InstalledRuntimePackage>("install_runtime_package", {
          packageId: pkg.id,
          category: pkg.category,
        });
        // 若安装了模型且当前尚未有可用模型，自动切换为该模型
        if (pkg.category === "ocr-model" && !hasAnyModelInstalled) {
          await updateOcrConfig({ modelId: pkg.id });
        }
        await refreshState(false);
        setActionNotice(`已通过 SHA-256 校验并安装「${pkg.name}」`);
      } catch (err) {
        setActionError(err instanceof Error ? err.message : String(err));
      } finally {
        setInstallingId(null);
        setProgress(null);
      }
    },
    [hasAnyModelInstalled, refreshState, updateOcrConfig]
  );

  const handleQuickInstallRecommended = useCallback(async () => {
    if (!recommendedRuntime || !recommendedModel) return;
    setActionError(null);
    setBatchInstalling(true);
    try {
      if (!hasAnyRuntimeInstalled) {
        await installSinglePackage(recommendedRuntime);
      }
      if (!hasAnyModelInstalled) {
        await installSinglePackage(recommendedModel);
        await updateOcrConfig({ modelId: recommendedModel.id });
      }
      setActionNotice("高精度 RapidOCR 运行时与推荐模型已全部就绪");
    } finally {
      setBatchInstalling(false);
    }
  }, [
    hasAnyModelInstalled,
    hasAnyRuntimeInstalled,
    installSinglePackage,
    recommendedModel,
    recommendedRuntime,
    updateOcrConfig,
  ]);

  const handleRemovePackage = useCallback(
    async (category: string, packageId: string, label: string) => {
      const key = `${category}:${packageId}`;
      setActionError(null);
      setRemovingKey(key);
      try {
        await invoke<boolean>("remove_runtime_package", {
          category,
          packageId,
        });
        setConfirmRemoveKey(null);
        await refreshState(false);
        setActionNotice(`已卸载「${label}」并释放本地空间`);
      } catch (err) {
        setActionError(err instanceof Error ? err.message : String(err));
      } finally {
        setRemovingKey(null);
      }
    },
    [refreshState]
  );

  const handleShutdownSidecar = useCallback(async () => {
    setStoppingSidecar(true);
    try {
      await invoke<boolean>("shutdown_ocr_sidecar");
      const caps = await invoke<OcrCapabilities>("get_ocr_capabilities");
      setCapabilities(caps);
      setActionNotice("已退出 OCR Sidecar 进程并释放全部推理内存");
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setStoppingSidecar(false);
    }
  }, []);

  const activeEngineLabel = useMemo(() => {
    if (!capabilities) return "检测中...";
    if (capabilities.activeEngine === "rapidocr") {
      return "RapidOCR 高精度";
    }
    if (capabilities.activeEngine === "system") {
      return "Windows 原生 WinRT";
    }
    return "暂无可用引擎";
  }, [capabilities]);

  const isBusy = Boolean(installingId || batchInstalling || removingKey);

  const renderPackageRow = (pkg: RuntimePackageSpec) => {
    const key = `${pkg.category}:${pkg.id}`;
    const installed = installedByKey.get(key);
    const isThisInstalling = installingId === key;
    const isModel = pkg.category === "ocr-model";
    const isActiveModel = isModel && Boolean(installed) && ocrCfg.modelId === pkg.id;
    const hasUpdate = Boolean(installed && installed.version !== pkg.version);
    const totalSize = calcPackageSizeBytes(pkg);

    const activeProgress =
      isThisInstalling && progress && progress.packageId === pkg.id
        ? progress
        : null;

    return (
      <div key={key} className="win-ocr-pkg-row">
        <div className="win-ocr-pkg-top">
          <div className="win-ocr-pkg-info">
            <div className="win-custom-row-title-line">
              <span className="win-custom-row-title">{pkg.name}</span>
              <span className="win-tag-pill">v{pkg.version}</span>
              {totalSize > 0 && (
                <span className="win-tag-pill">{formatBytes(totalSize)}</span>
              )}
              {installed && (
                <span className="win-ocr-badge is-installed">
                  <Check size={11} />
                  {hasUpdate ? `已装 v${installed.version}` : "已安装"}
                </span>
              )}
              {isActiveModel && (
                <span className="win-ocr-badge is-active-model">当前使用</span>
              )}
            </div>
            <div className="win-ocr-pkg-desc">
              {pkg.description || pkg.id}
            </div>
          </div>

          <div className="win-custom-row-actions">
            {isModel && installed && !isActiveModel && (
              <button
                type="button"
                className="win-btn"
                disabled={isBusy}
                onClick={() => void updateOcrConfig({ modelId: pkg.id })}
              >
                设为默认
              </button>
            )}

            {(!installed || hasUpdate) && (
              <button
                type="button"
                className="win-btn win-btn-primary"
                disabled={isBusy}
                onClick={() => void installSinglePackage(pkg)}
              >
                {isThisInstalling ? (
                  <>
                    <Loader2 size={13} className="win-spin" />
                    <span>安装中</span>
                  </>
                ) : (
                  <>
                    <Download size={13} />
                    <span>{hasUpdate ? "更新" : "下载安装"}</span>
                  </>
                )}
              </button>
            )}

            {installed && (
              confirmRemoveKey === key ? (
                <div className="win-ocr-confirm-group">
                  <button
                    type="button"
                    className="win-btn win-btn-danger"
                    disabled={removingKey === key}
                    onClick={() =>
                      void handleRemovePackage(pkg.category, pkg.id, pkg.name)
                    }
                  >
                    {removingKey === key ? "卸载中..." : "确认卸载"}
                  </button>
                  <button
                    type="button"
                    className="win-btn"
                    onClick={() => setConfirmRemoveKey(null)}
                  >
                    取消
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="win-icon-btn-subtle"
                  title="卸载此运行时包"
                  disabled={isBusy}
                  onClick={() => setConfirmRemoveKey(key)}
                >
                  <Trash2 size={14} />
                </button>
              )
            )}
          </div>
        </div>

        {activeProgress && (
          <div className="win-ocr-progress-box">
            <div className="win-ocr-progress-meta">
              <span>
                {phaseLabel(activeProgress.phase)} · {activeProgress.fileName}（
                {Math.min(activeProgress.fileIndex + 1, activeProgress.totalFiles)}/
                {activeProgress.totalFiles}）
              </span>
              <span className="win-ocr-progress-nums">
                {formatBytes(activeProgress.downloaded)}
                {activeProgress.total ? ` / ${formatBytes(activeProgress.total)}` : ""}
                {typeof activeProgress.percent === "number"
                  ? ` (${activeProgress.percent}%)`
                  : ""}
              </span>
            </div>
            <div className="win-ocr-progress-track">
              <div
                className={`win-ocr-progress-bar ${
                  activeProgress.phase === "verifying" ||
                  activeProgress.phase === "extracting"
                    ? "is-indeterminate"
                    : ""
                }`}
                style={{
                  width:
                    typeof activeProgress.percent === "number"
                      ? `${Math.max(4, Math.min(100, activeProgress.percent))}%`
                      : "35%",
                }}
              />
            </div>
          </div>
        )}
      </div>
    );
  };

  const renderLocalOnlyRow = (item: InstalledRuntimePackage) => {
    const key = `${item.category}:${item.id}`;
    const isModel = item.category === "ocr-model";
    const isActiveModel = isModel && ocrCfg.modelId === item.id;

    return (
      <div key={key} className="win-ocr-pkg-row">
        <div className="win-ocr-pkg-top">
          <div className="win-ocr-pkg-info">
            <div className="win-custom-row-title-line">
              <span className="win-custom-row-title">{item.id}</span>
              <span className="win-tag-pill">v{item.version}</span>
              <span className="win-ocr-badge is-installed">本地已安装</span>
              {isActiveModel && (
                <span className="win-ocr-badge is-active-model">当前使用</span>
              )}
            </div>
            <div className="win-ocr-pkg-desc">{item.dir}</div>
          </div>

          <div className="win-custom-row-actions">
            {isModel && !isActiveModel && (
              <button
                type="button"
                className="win-btn"
                disabled={isBusy}
                onClick={() => void updateOcrConfig({ modelId: item.id })}
              >
                设为默认
              </button>
            )}
            {confirmRemoveKey === key ? (
              <div className="win-ocr-confirm-group">
                <button
                  type="button"
                  className="win-btn win-btn-danger"
                  disabled={removingKey === key}
                  onClick={() =>
                    void handleRemovePackage(item.category, item.id, item.id)
                  }
                >
                  {removingKey === key ? "卸载中..." : "确认卸载"}
                </button>
                <button
                  type="button"
                  className="win-btn"
                  onClick={() => setConfirmRemoveKey(null)}
                >
                  取消
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="win-icon-btn-subtle"
                title="卸载本地包"
                disabled={isBusy}
                onClick={() => setConfirmRemoveKey(key)}
              >
                <Trash2 size={14} />
              </button>
            )}
          </div>
        </div>
      </div>
    );
  };

  return (
    <>
      <div className="win-pane-header">
        <div className="win-pane-header-text">
          <div className="win-pane-title">OCR 与本地模型</div>
          <div className="win-pane-subtitle">
            管理截图与插件共用的离线文字识别引擎、空闲内存回收及按需下载的高精度模型包
          </div>
        </div>
        <button
          type="button"
          className="win-btn"
          disabled={refreshing || isBusy}
          onClick={() => void refreshState(true)}
        >
          <RefreshCw size={13} className={refreshing ? "win-spin" : ""} />
          <span>{refreshing ? "刷新中" : "刷新清单"}</span>
        </button>
      </div>

      {/* 当前状态概览条 */}
      <div className="win-ocr-status-bar">
        <div className="win-ocr-status-left">
          <span
            className={`win-ocr-dot ${
              capabilities?.activeEngine === "rapidocr"
                ? "is-rapid"
                : capabilities?.activeEngine === "system"
                  ? "is-system"
                  : "is-none"
            }`}
          />
          <span className="win-ocr-status-text">
            当前生效：<strong>{activeEngineLabel}</strong>
            {capabilities?.activeModelId ? ` · 模型 ${capabilities.activeModelId}` : ""}
          </span>
        </div>
        <div className="win-ocr-status-right">
          {capabilities?.sidecarRunning ? (
            <button
              type="button"
              className="win-btn"
              disabled={stoppingSidecar}
              onClick={() => void handleShutdownSidecar()}
            >
              <Power size={13} />
              <span>{stoppingSidecar ? "释放中..." : "释放常驻内存"}</span>
            </button>
          ) : (
            <span className="win-tag-pill">空闲 0 MB 内存</span>
          )}
        </div>
      </div>

      {actionNotice && (
        <div className="win-regex-test-status is-match">{actionNotice}</div>
      )}
      {actionError && (
        <div className="win-regex-test-status is-error">{actionError}</div>
      )}

      {/* 1. OCR 引擎策略 */}
      <SettingsCard
        icon={<ScanText size={16} />}
        title="OCR 识别引擎"
        description={
          ocrCfg.provider === "rapidocr" && !hasAnyRuntimeInstalled
            ? "已选择高精度 RapidOCR，但尚未安装本地运行时或模型包，请先在下方一键下载"
            : capabilities?.activeEngine === "rapidocr"
              ? "已启用 RapidOCR / PP-OCR 深度学习引擎（免预处理、中英混排与暗色截图高精度）"
              : "自动模式优先使用已安装的高精度 RapidOCR，未安装或异常时无感降级至 Windows 原生 OCR"
        }
        action={
          <SegmentedControl
            options={PROVIDER_OPTIONS}
            value={ocrCfg.provider}
            onChange={(provider) => void updateOcrConfig({ provider })}
          />
        }
      />

      {/* 2. 空闲自动退出与推理加速 */}
      <SettingsCard
        icon={<Timer size={16} />}
        title="Sidecar 空闲自动退出"
        description="连续识别期间复用意图热进程以实现毫秒级响应，空闲超时后自动退出释放全部 ONNX 推理内存"
        action={
          <SegmentedControl
            options={IDLE_TIMEOUT_OPTIONS}
            value={
              IDLE_TIMEOUT_OPTIONS.some((o) => o.value === ocrCfg.idleTimeoutSeconds)
                ? ocrCfg.idleTimeoutSeconds
                : 90
            }
            onChange={(idleTimeoutSeconds) =>
              void updateOcrConfig({ idleTimeoutSeconds })
            }
          />
        }
      >
        <div className="win-ocr-sub-row">
          <div className="win-ocr-sub-text">
            <div className="win-custom-row-title">跳过 180° 方向分类（skipCls）</div>
            <div className="win-ocr-pkg-desc">
              桌面屏幕截图几乎不存在倒置文字，跳过方向分类可减少约 20%~30% 单次识别耗时
            </div>
          </div>
          <WinToggleSwitch
            checked={ocrCfg.skipCls}
            onChange={(skipCls) => void updateOcrConfig({ skipCls })}
            ariaLabel="跳过 180° 方向分类"
          />
        </div>
      </SettingsCard>

      {/* 3. 一键安装高精度组合横幅 */}
      {canQuickInstall && recommendedRuntime && recommendedModel && (
        <div className="win-ocr-banner">
          <div className="win-ocr-banner-main">
            <div className="win-ocr-banner-title">
              <Sparkles size={14} />
              <span>一键安装高精度离线 OCR 套件</span>
            </div>
            <div className="win-ocr-pkg-desc">
              按需下载「{recommendedRuntime.name}」与「{recommendedModel.name}」，全程强制
              SHA-256 校验，装完即用且空闲自动释放内存。
            </div>
          </div>
          <button
            type="button"
            className="win-btn win-btn-primary"
            disabled={isBusy}
            onClick={() => void handleQuickInstallRecommended()}
          >
            {batchInstalling ? (
              <>
                <Loader2 size={13} className="win-spin" />
                <span>部署中...</span>
              </>
            ) : (
              <>
                <Download size={13} />
                <span>一键下载安装</span>
              </>
            )}
          </button>
        </div>
      )}

      {/* 4. 运行时与模型包清单 */}
      <SettingsCard
        icon={<Cpu size={16} />}
        title="OCR 推理运行时（ocr-runtime）"
        description="独立隔离的本地推理进程，主程序零重型依赖；通过多源镜像下载并校验 SHA-256"
        action={
          <span className="win-ocr-shield">
            <ShieldCheck size={13} />
            <span>SHA-256 强校验</span>
          </span>
        }
      >
        {loading ? (
          <div className="win-ocr-empty">正在拉取 runtimes.json 清单...</div>
        ) : runtimePackages.length === 0 && extraInstalledRuntimes.length === 0 ? (
          <div className="win-ocr-empty">
            <AlertCircle size={14} />
            <span>
              {manifestError
                ? `清单获取失败（${manifestError}），可点击右上角「刷新清单」重试`
                : "当前平台暂未在 runtimes.json 中发布可用的 OCR 运行时包"}
            </span>
          </div>
        ) : (
          <div className="win-ocr-pkg-list">
            {runtimePackages.map(renderPackageRow)}
            {extraInstalledRuntimes.map(renderLocalOnlyRow)}
          </div>
        )}
      </SettingsCard>

      <SettingsCard
        icon={<HardDrive size={16} />}
        title="本地识别模型包（ocr-model）"
        description="按需下载多语言或高精度 PP-OCR 模型，支持随时切换默认模型或卸载释放磁盘空间"
      >
        {loading ? (
          <div className="win-ocr-empty">正在加载模型清单...</div>
        ) : modelPackages.length === 0 && extraInstalledModels.length === 0 ? (
          <div className="win-ocr-empty">
            <AlertCircle size={14} />
            <span>
              {manifestError
                ? "暂无法获取远程模型清单，可稍后刷新重试"
                : "当前平台暂未发布可用的 OCR 模型包"}
            </span>
          </div>
        ) : (
          <div className="win-ocr-pkg-list">
            {modelPackages.map(renderPackageRow)}
            {extraInstalledModels.map(renderLocalOnlyRow)}
          </div>
        )}
      </SettingsCard>
    </>
  );
};
