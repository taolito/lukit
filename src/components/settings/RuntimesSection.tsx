import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AlertCircle,
  Check,
  Cpu,
  Download,
  HardDrive,
  Loader2,
  Pause,
  Play,
  Power,
  RefreshCw,
  ScanText,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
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
  modelId: "",
  idleTimeoutSeconds: 90,
  skipCls: true,
};

const PROVIDER_OPTIONS: Array<{ value: OcrProviderMode; label: string }> = [
  { value: "auto", label: "自动" },
  { value: "rapidocr", label: "RapidOCR" },
  { value: "system", label: "系统原生" },
];

const IDLE_TIMEOUT_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 0, label: "立即" },
  { value: 30, label: "30 秒" },
  { value: 90, label: "90 秒" },
  { value: 300, label: "5 分钟" },
];

const CAPABILITY_TITLES: Record<string, string> = {
  ocr: "文字识别（OCR）",
  tts: "语音合成（TTS）",
  stt: "语音识别（STT）",
  asr: "语音识别（ASR）",
  embedding: "语义向量（Embedding）",
  llm: "本地大模型（LLM）",
  ffmpeg: "音视频处理（FFmpeg）",
};

function getCapabilityTitle(cap: string): string {
  const norm = cap.toLowerCase();
  return CAPABILITY_TITLES[norm] ?? `${cap.toUpperCase()} 运行时`;
}

function parseCategoryCapability(category: string): {
  capability: string;
  kind: "runtime" | "model";
} | null {
  const norm = category.trim().toLowerCase();
  if (norm.endsWith("-runtime")) {
    return { capability: norm.slice(0, -"-runtime".length), kind: "runtime" };
  }
  if (norm.endsWith("-model")) {
    return { capability: norm.slice(0, -"-model".length), kind: "model" };
  }
  return null;
}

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
      return "下载中";
    case "paused":
      return "已暂停";
    case "canceled":
      return "已取消";
    case "verifying":
      return "校验中";
    case "extracting":
      return "解压中";
    case "installing":
      return "安装中";
    case "done":
      return "已完成";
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

function modelMatchesRuntime(
  model: { meta?: Record<string, unknown> },
  runtime: { meta?: Record<string, unknown> }
): boolean {
  const rtEngine =
    typeof runtime.meta?.engine === "string"
      ? runtime.meta.engine.trim().toLowerCase()
      : "";
  const modelEngine =
    typeof model.meta?.engine === "string"
      ? model.meta.engine.trim().toLowerCase()
      : "";
  if (!rtEngine || !modelEngine) return true;
  return rtEngine === modelEngine;
}

export interface RuntimesSectionProps {
  config: LukitConfig;
  appInfo: AppInfo | null;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
}

interface CapabilityGroupData {
  capability: string;
  runtimeCategory: string;
  modelCategory: string;
  runtimes: RuntimePackageSpec[];
  extraInstalledRuntimes: InstalledRuntimePackage[];
  models: RuntimePackageSpec[];
  extraInstalledModels: InstalledRuntimePackage[];
}

interface ModelModalState {
  capability: string;
  runtimeName: string;
  runtimeMeta?: Record<string, unknown>;
}

export const RuntimesSection: React.FC<RuntimesSectionProps> = ({
  config,
  appInfo,
  onUpdateConfig,
}) => {
  const ocrCfg: OcrConfig = useMemo(
    () => ({
      provider: config.ocr?.provider ?? DEFAULT_OCR_CONFIG.provider,
      modelId: (config.ocr?.modelId ?? "").trim(),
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

  const autoInstallRuntimes =
    typeof config.autoInstallPluginRuntimes === "boolean"
      ? config.autoInstallPluginRuntimes
      : true;

  const [capabilities, setCapabilities] = useState<OcrCapabilities | null>(null);
  const [manifest, setManifest] = useState<RuntimesManifestDocument | null>(null);
  const [installedList, setInstalledList] = useState<InstalledRuntimePackage[]>([]);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [manifestError, setManifestError] = useState<string | null>(null);

  const [installingId, setInstallingId] = useState<string | null>(null);
  const [batchInstallingKey, setBatchInstallingKey] = useState<string | null>(null);
  const [progress, setProgress] = useState<RuntimeInstallProgressEvent | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [confirmRemoveKey, setConfirmRemoveKey] = useState<string | null>(null);
  const [removingKey, setRemovingKey] = useState<string | null>(null);
  const [stoppingSidecar, setStoppingSidecar] = useState(false);
  const [modelModal, setModelModal] = useState<ModelModalState | null>(null);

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
      // ignore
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
      const evt = e.payload;
      if (evt.phase === "canceled") {
        setProgress((cur) =>
          cur && cur.packageId === evt.packageId ? null : cur
        );
        return;
      }
      setProgress(evt);
      if (evt.phase === "done") {
        void refreshState(false);
        window.setTimeout(() => {
          setProgress((cur) =>
            cur && cur.packageId === evt.packageId && cur.phase === "done"
              ? null
              : cur
          );
        }, 1200);
      }
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, [refreshState]);

  useEffect(() => {
    if (!actionNotice) return;
    const t = window.setTimeout(() => setActionNotice(null), 3000);
    return () => window.clearTimeout(t);
  }, [actionNotice]);

  useEffect(() => {
    if (!modelModal) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setModelModal(null);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [modelModal]);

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

  const toggleAutoInstallRuntimes = useCallback(
    async (enabled: boolean) => {
      await onUpdateConfig({
        ...config,
        autoInstallPluginRuntimes: enabled,
      });
    },
    [config, onUpdateConfig]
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

  const capabilityGroups = useMemo<CapabilityGroupData[]>(() => {
    const capOrder: string[] = ["ocr"];
    const addCap = (cap: string) => {
      if (!capOrder.includes(cap)) capOrder.push(cap);
    };

    for (const pkg of platformPackages) {
      const parsed = parseCategoryCapability(pkg.category);
      if (parsed) addCap(parsed.capability);
    }
    for (const item of installedList) {
      const parsed = parseCategoryCapability(item.category);
      if (parsed) addCap(parsed.capability);
    }

    return capOrder.map((capability) => {
      const runtimeCategory = `${capability}-runtime`;
      const modelCategory = `${capability}-model`;
      const runtimes = platformPackages.filter(
        (p) => p.category.toLowerCase() === runtimeCategory
      );
      const models = platformPackages.filter(
        (p) => p.category.toLowerCase() === modelCategory
      );
      const extraInstalledRuntimes = installedList.filter(
        (i) =>
          i.category.toLowerCase() === runtimeCategory &&
          !runtimes.some((p) => p.id === i.id)
      );
      const extraInstalledModels = installedList.filter(
        (i) =>
          i.category.toLowerCase() === modelCategory &&
          !models.some((p) => p.id === i.id)
      );
      return {
        capability,
        runtimeCategory,
        modelCategory,
        runtimes,
        extraInstalledRuntimes,
        models,
        extraInstalledModels,
      };
    });
  }, [platformPackages, installedList]);

  const hasAnyOcrModelInstalled = installedList.some(
    (i) => i.category === "ocr-model"
  );

  const effectiveOcrModelId = useMemo(() => {
    const installedOcr = installedList.filter((i) => i.category === "ocr-model");
    if (installedOcr.length === 0) return "";
    if (ocrCfg.modelId && installedOcr.some((i) => i.id === ocrCfg.modelId)) {
      return ocrCfg.modelId;
    }
    if (
      capabilities?.activeModelId &&
      installedOcr.some((i) => i.id === capabilities.activeModelId)
    ) {
      return capabilities.activeModelId;
    }
    if (
      capabilities?.recommendedModelId &&
      installedOcr.some((i) => i.id === capabilities.recommendedModelId)
    ) {
      return capabilities.recommendedModelId;
    }
    const manifestRec = platformPackages.find(
      (p) =>
        p.category.toLowerCase() === "ocr-model" &&
        p.meta?.recommended === true &&
        installedOcr.some((i) => i.id === p.id)
    );
    if (manifestRec) return manifestRec.id;
    const localRec = installedOcr.find((i) => i.meta?.recommended === true);
    return localRec?.id ?? installedOcr[0].id;
  }, [
    installedList,
    ocrCfg.modelId,
    capabilities?.activeModelId,
    capabilities?.recommendedModelId,
    platformPackages,
  ]);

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
        if (pkg.category === "ocr-model" && !hasAnyOcrModelInstalled) {
          await updateOcrConfig({ modelId: pkg.id });
        }
        await refreshState(false);
        setActionNotice(`已安装「${pkg.name}」`);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        if (msg.includes("已取消下载")) {
          setActionNotice(`已取消下载「${pkg.name}」`);
        } else {
          setActionError(msg);
        }
        throw err;
      } finally {
        setInstallingId(null);
        setProgress(null);
      }
    },
    [hasAnyOcrModelInstalled, refreshState, updateOcrConfig]
  );

  const handleInstallRuntimeWithRecommendedModel = useCallback(
    async (runtimePkg: RuntimePackageSpec, recommendedModel: RuntimePackageSpec | null) => {
      const key = `${runtimePkg.category}:${runtimePkg.id}`;
      setActionError(null);
      setBatchInstallingKey(key);
      try {
        await installSinglePackage(runtimePkg);
        if (
          recommendedModel &&
          !installedByKey.has(`${recommendedModel.category}:${recommendedModel.id}`)
        ) {
          await installSinglePackage(recommendedModel);
          if (recommendedModel.category === "ocr-model") {
            await updateOcrConfig({ modelId: recommendedModel.id });
          }
          setActionNotice(`已安装「${runtimePkg.name}」及推荐模型`);
        }
      } catch {
        // 错误已展示
      } finally {
        setBatchInstallingKey(null);
      }
    },
    [installSinglePackage, installedByKey, updateOcrConfig]
  );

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
        setActionNotice(`已卸载「${label}」`);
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
      setActionNotice("已释放 OCR 推理内存");
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setStoppingSidecar(false);
    }
  }, []);

  const activeEngineLabel = useMemo(() => {
    if (!capabilities) return "检测中...";
    if (capabilities.activeEngine === "rapidocr") return "RapidOCR";
    if (capabilities.activeEngine === "system") return "系统原生";
    return "未就绪";
  }, [capabilities]);

  const executionModeBadge = useMemo(() => {
    if (!capabilities || capabilities.activeEngine === "none") return null;
    if (capabilities.executionMode === "directml") {
      const gpuTip = capabilities.gpuName
        ? `DirectML GPU 加速（${capabilities.gpuName}）${capabilities.executionModeVerified ? " · 运行中已确认" : " · 已就绪"}`
        : "DirectML GPU 加速";
      return {
        label: "GPU · DirectML",
        isGpu: true,
        title: gpuTip,
      };
    }
    if (capabilities.executionMode === "cpu") {
      const cpuTip = capabilities.gpuAvailable
        ? `当前为 CPU 推理（本机检测到 ${capabilities.gpuName ?? "GPU"}，更新运行时至 DirectML 版本可自动启用 GPU 加速）`
        : "当前为 CPU 推理（未检测到可用硬件 GPU）";
      return {
        label: "CPU 推理",
        isGpu: false,
        title: cpuTip,
      };
    }
    if (capabilities.executionMode === "system") {
      return {
        label: "系统原生",
        isGpu: false,
        title: "使用操作系统自带文字识别引擎",
      };
    }
    return null;
  }, [capabilities]);

  const isBusy = Boolean(installingId || batchInstallingKey || removingKey);

  const handlePauseDownload = useCallback((evt: RuntimeInstallProgressEvent) => {
    void invoke<boolean>("pause_runtime_download", {
      category: evt.category,
      packageId: evt.packageId,
    });
  }, []);

  const handleResumeDownload = useCallback((evt: RuntimeInstallProgressEvent) => {
    void invoke<boolean>("resume_runtime_download", {
      category: evt.category,
      packageId: evt.packageId,
    });
  }, []);

  const handleCancelDownload = useCallback((evt: RuntimeInstallProgressEvent) => {
    void invoke<boolean>("cancel_runtime_download", {
      category: evt.category,
      packageId: evt.packageId,
    });
  }, []);

  const renderProgressBox = (evt: RuntimeInstallProgressEvent) => {
    const canControl = evt.phase === "downloading" || evt.phase === "paused";
    const isPaused = evt.phase === "paused";
    return (
      <div className="win-ocr-progress-box">
        <div className="win-ocr-progress-meta">
          <span className="win-ocr-progress-label">
            {phaseLabel(evt.phase)} · {evt.fileName}（
            {Math.min(Math.max(evt.fileIndex, 1), Math.max(evt.totalFiles, 1))}/
            {Math.max(evt.totalFiles, 1)}）
          </span>
          <div className="win-ocr-progress-right">
            <span className="win-ocr-progress-nums">
              {formatBytes(evt.downloaded)}
              {evt.total ? ` / ${formatBytes(evt.total)}` : ""}
              {typeof evt.percent === "number" ? ` (${evt.percent}%)` : ""}
            </span>
            {canControl && (
              <div className="win-ocr-progress-actions">
                <button
                  type="button"
                  className="win-progress-ctrl-btn"
                  title={isPaused ? "继续下载" : "暂停下载"}
                  onClick={() =>
                    isPaused
                      ? handleResumeDownload(evt)
                      : handlePauseDownload(evt)
                  }
                >
                  {isPaused ? <Play size={11} /> : <Pause size={11} />}
                  <span>{isPaused ? "继续" : "暂停"}</span>
                </button>
                <button
                  type="button"
                  className="win-progress-ctrl-btn is-cancel"
                  title="取消下载"
                  onClick={() => handleCancelDownload(evt)}
                >
                  <X size={11} />
                  <span>取消</span>
                </button>
              </div>
            )}
          </div>
        </div>
        <div className="win-ocr-progress-track">
          <div
            className={`win-ocr-progress-bar ${
              evt.phase === "verifying" ||
              evt.phase === "extracting" ||
              evt.phase === "installing"
                ? "is-indeterminate"
                : ""
            } ${isPaused ? "is-paused" : ""}`}
            style={{
              width:
                typeof evt.percent === "number"
                  ? `${Math.max(4, Math.min(100, evt.percent))}%`
                  : "35%",
            }}
          />
        </div>
      </div>
    );
  };

  // 紧凑单行模型控制条（仅在“该运行时存在关联模型 且 运行时已安装”时显示）
  const renderCompactModelBar = (
    capability: string,
    runtimeName: string,
    runtimeMeta: Record<string, unknown> | undefined,
    matchingModels: RuntimePackageSpec[],
    matchingLocalModels: InstalledRuntimePackage[]
  ) => {
    const installedModelOptions: Array<{ id: string; label: string }> = [];
    for (const m of matchingModels) {
      if (installedByKey.has(`${m.category}:${m.id}`)) {
        installedModelOptions.push({ id: m.id, label: m.name });
      }
    }
    for (const m of matchingLocalModels) {
      installedModelOptions.push({ id: m.id, label: m.id });
    }

    const totalCount = matchingModels.length + matchingLocalModels.length;
    const installedCount = installedModelOptions.length;
    const activeModelProgress =
      progress &&
      progress.category.toLowerCase() === `${capability}-model` &&
      progress.phase !== "done"
        ? progress
        : null;

    const currentValue =
      capability === "ocr" &&
      effectiveOcrModelId &&
      installedModelOptions.some((o) => o.id === effectiveOcrModelId)
        ? effectiveOcrModelId
        : installedModelOptions[0]?.id ?? "";

    return (
      <div className="win-runtime-model-bar">
        <div className="win-runtime-model-bar-top">
          <div className="win-runtime-model-bar-left">
            <HardDrive size={13} />
            <span className="win-runtime-model-label">模型</span>
            {installedCount > 0 ? (
              <select
                className="win-runtime-model-select"
                value={currentValue}
                disabled={isBusy || capability !== "ocr"}
                onChange={(e) => {
                  if (capability === "ocr") {
                    void updateOcrConfig({ modelId: e.target.value });
                  }
                }}
              >
                {installedModelOptions.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
            ) : (
              <span className="win-runtime-model-empty">尚未下载模型</span>
            )}
          </div>
          <button
            type="button"
            className={installedCount === 0 ? "win-btn-primary" : "win-btn-secondary"}
            onClick={() =>
              setModelModal({
                capability,
                runtimeName,
                runtimeMeta,
              })
            }
          >
            <SlidersHorizontal size={12} />
            <span>
              {installedCount === 0
                ? "选择并下载模型"
                : `管理模型 (${installedCount}/${totalCount})`}
            </span>
          </button>
        </div>
        {activeModelProgress && renderProgressBox(activeModelProgress)}
      </div>
    );
  };

  const renderRuntimeCard = (pkg: RuntimePackageSpec, group: CapabilityGroupData) => {
    const key = `${pkg.category}:${pkg.id}`;
    const installed = installedByKey.get(key);
    const isThisInstalling =
      installingId === key ||
      (progress?.packageId === pkg.id &&
        progress?.category === pkg.category &&
        progress.phase !== "done");
    const isBatchInstalling = batchInstallingKey === key;
    const hasUpdate = Boolean(installed && installed.version !== pkg.version);
    const totalSize = calcPackageSizeBytes(pkg);
    const activeProgress =
      progress && progress.packageId === pkg.id && progress.category === pkg.category
        ? progress
        : null;

    const matchingModels = group.models.filter((m) => modelMatchesRuntime(m, pkg));
    const matchingLocalModels = group.extraInstalledModels.filter((m) =>
      modelMatchesRuntime(m, pkg)
    );
    // 仅当该运行时确实有关联模型时才展示模型交互；无模型运行时（如 ffmpeg）保持纯净
    const supportsModels =
      matchingModels.length > 0 ||
      matchingLocalModels.length > 0 ||
      pkg.meta?.requiresModel === true;

    const hwRecommendedId =
      group.capability === "ocr" ? capabilities?.recommendedModelId : undefined;
    const recommendedModel =
      (hwRecommendedId
        ? matchingModels.find((m) => m.id === hwRecommendedId)
        : undefined) ??
      matchingModels.find((m) => m.meta?.recommended === true) ??
      matchingModels[0] ??
      null;

    return (
      <div key={key} className="win-runtime-card">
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
            </div>
            {pkg.description && (
              <div className="win-ocr-pkg-desc">{pkg.description}</div>
            )}
          </div>

          <div className="win-custom-row-actions">
            {!installed && supportsModels && recommendedModel && (
              <button
                type="button"
                className="win-btn-primary"
                disabled={isBusy}
                onClick={() =>
                  void handleInstallRuntimeWithRecommendedModel(pkg, recommendedModel)
                }
              >
                {isBatchInstalling ? (
                  <>
                    <Loader2 size={13} className="win-spin" />
                    <span>部署中</span>
                  </>
                ) : (
                  <>
                    <Sparkles size={13} />
                    <span>一键安装</span>
                  </>
                )}
              </button>
            )}

            {(!installed || hasUpdate) && (
              <button
                type="button"
                className={
                  installed || !supportsModels || !recommendedModel
                    ? "win-btn-primary"
                    : "win-btn-secondary"
                }
                disabled={isBusy}
                onClick={() => void installSinglePackage(pkg)}
              >
                {isThisInstalling && !isBatchInstalling ? (
                  <>
                    <Loader2 size={13} className="win-spin" />
                    <span>安装中</span>
                  </>
                ) : (
                  <>
                    <Download size={13} />
                    <span>
                      {hasUpdate
                        ? "更新"
                        : supportsModels && recommendedModel
                          ? "仅装运行时"
                          : "安装"}
                    </span>
                  </>
                )}
              </button>
            )}

            {installed &&
              (confirmRemoveKey === key ? (
                <div className="win-ocr-confirm-group">
                  <button
                    type="button"
                    className="win-btn-warn"
                    disabled={removingKey === key}
                    onClick={() =>
                      void handleRemovePackage(pkg.category, pkg.id, pkg.name)
                    }
                  >
                    {removingKey === key ? "卸载中..." : "确认卸载"}
                  </button>
                  <button
                    type="button"
                    className="win-btn-secondary"
                    onClick={() => setConfirmRemoveKey(null)}
                  >
                    取消
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="win-icon-btn-subtle"
                  title="卸载"
                  disabled={isBusy}
                  onClick={() => setConfirmRemoveKey(key)}
                >
                  <Trash2 size={14} />
                </button>
              ))}
          </div>
        </div>

        {activeProgress && renderProgressBox(activeProgress)}

        {installed &&
          supportsModels &&
          renderCompactModelBar(
            group.capability,
            pkg.name,
            pkg.meta,
            matchingModels,
            matchingLocalModels
          )}
      </div>
    );
  };

  const renderLocalRuntimeCard = (
    item: InstalledRuntimePackage,
    group: CapabilityGroupData
  ) => {
    const key = `${item.category}:${item.id}`;
    const matchingModels = group.models.filter((m) => modelMatchesRuntime(m, item));
    const matchingLocalModels = group.extraInstalledModels.filter((m) =>
      modelMatchesRuntime(m, item)
    );
    const supportsModels =
      matchingModels.length > 0 ||
      matchingLocalModels.length > 0 ||
      item.meta?.requiresModel === true;

    return (
      <div key={key} className="win-runtime-card">
        <div className="win-ocr-pkg-top">
          <div className="win-ocr-pkg-info">
            <div className="win-custom-row-title-line">
              <span className="win-custom-row-title">{item.id}</span>
              <span className="win-tag-pill">v{item.version}</span>
              <span className="win-ocr-badge is-installed">本地已安装</span>
            </div>
          </div>

          <div className="win-custom-row-actions">
            {confirmRemoveKey === key ? (
              <div className="win-ocr-confirm-group">
                <button
                  type="button"
                  className="win-btn-warn"
                  disabled={removingKey === key}
                  onClick={() =>
                    void handleRemovePackage(item.category, item.id, item.id)
                  }
                >
                  {removingKey === key ? "卸载中..." : "确认卸载"}
                </button>
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={() => setConfirmRemoveKey(null)}
                >
                  取消
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="win-icon-btn-subtle"
                title="卸载"
                disabled={isBusy}
                onClick={() => setConfirmRemoveKey(key)}
              >
                <Trash2 size={14} />
              </button>
            )}
          </div>
        </div>

        {supportsModels &&
          renderCompactModelBar(
            group.capability,
            item.id,
            item.meta,
            matchingModels,
            matchingLocalModels
          )}
      </div>
    );
  };

  // 弹窗内模型列表数据
  const modalGroup = modelModal
    ? capabilityGroups.find((g) => g.capability === modelModal.capability) ?? null
    : null;
  const modalModels = useMemo(() => {
    if (!modelModal || !modalGroup) return [];
    return modalGroup.models.filter((m) =>
      modelMatchesRuntime(m, { meta: modelModal.runtimeMeta })
    );
  }, [modelModal, modalGroup]);
  const modalLocalModels = useMemo(() => {
    if (!modelModal || !modalGroup) return [];
    return modalGroup.extraInstalledModels.filter((m) =>
      modelMatchesRuntime(m, { meta: modelModal.runtimeMeta })
    );
  }, [modelModal, modalGroup]);

  return (
    <>
      <div className="win-pane-header">
        <div className="win-pane-header-text">
          <div className="win-pane-title">本地运行时</div>
          <div className="win-pane-subtitle">管理插件共享的本地运行时与按需组件</div>
        </div>
        <button
          type="button"
          className="win-btn-secondary"
          disabled={refreshing || isBusy}
          onClick={() => void refreshState(true)}
        >
          <RefreshCw size={13} className={refreshing ? "win-spin" : ""} />
          <span>{refreshing ? "刷新中" : "刷新"}</span>
        </button>
      </div>

      {actionNotice && (
        <div className="win-regex-test-status is-match">{actionNotice}</div>
      )}
      {actionError && (
        <div className="win-regex-test-status is-error">{actionError}</div>
      )}

      <SettingsCard
        icon={<Sparkles size={16} />}
        title="自动下载插件所需运行时"
        description="安装依赖本地运行时的插件时，自动在后台下载对应组件"
        action={
          <WinToggleSwitch
            checked={autoInstallRuntimes}
            onChange={(enabled) => void toggleAutoInstallRuntimes(enabled)}
            ariaLabel="自动下载插件所需运行时"
          />
        }
      />

      {capabilityGroups.map((group) => {
        const isOcr = group.capability === "ocr";
        const hasAnyRuntime =
          group.runtimes.length > 0 || group.extraInstalledRuntimes.length > 0;

        return (
          <SettingsCard
            key={group.capability}
            icon={isOcr ? <ScanText size={16} /> : <Cpu size={16} />}
            title={getCapabilityTitle(group.capability)}
            action={
              <span className="win-ocr-shield">
                <ShieldCheck size={13} />
                <span>SHA-256</span>
              </span>
            }
          >
            {isOcr && (
              <div className="win-runtime-ocr-controls">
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
                      <strong>{activeEngineLabel}</strong>
                      {capabilities?.activeModelId
                        ? ` · ${capabilities.activeModelId}`
                        : ""}
                    </span>
                    {executionModeBadge && (
                      <span
                        className={
                          executionModeBadge.isGpu
                            ? "win-ocr-badge is-active-model"
                            : "win-tag-pill"
                        }
                        title={executionModeBadge.title}
                      >
                        {executionModeBadge.label}
                      </span>
                    )}
                  </div>
                  <div className="win-ocr-status-right">
                    {capabilities?.sidecarRunning ? (
                      <button
                        type="button"
                        className="win-btn-secondary"
                        disabled={stoppingSidecar}
                        onClick={() => void handleShutdownSidecar()}
                      >
                        <Power size={13} />
                        <span>{stoppingSidecar ? "释放中..." : "释放内存"}</span>
                      </button>
                    ) : (
                      <span className="win-tag-pill">空闲 0 MB</span>
                    )}
                  </div>
                </div>

                <div className="win-ocr-sub-row">
                  <div className="win-custom-row-title">识别引擎</div>
                  <SegmentedControl
                    options={PROVIDER_OPTIONS}
                    value={ocrCfg.provider}
                    onChange={(provider) => void updateOcrConfig({ provider })}
                  />
                </div>

                <div className="win-ocr-sub-row">
                  <div className="win-custom-row-title">空闲自动退出</div>
                  <SegmentedControl
                    options={IDLE_TIMEOUT_OPTIONS}
                    value={
                      IDLE_TIMEOUT_OPTIONS.some(
                        (o) => o.value === ocrCfg.idleTimeoutSeconds
                      )
                        ? ocrCfg.idleTimeoutSeconds
                        : 90
                    }
                    onChange={(idleTimeoutSeconds) =>
                      void updateOcrConfig({ idleTimeoutSeconds })
                    }
                  />
                </div>

                <div className="win-ocr-sub-row">
                  <div className="win-custom-row-title">跳过 180° 方向分类</div>
                  <WinToggleSwitch
                    checked={ocrCfg.skipCls}
                    onChange={(skipCls) => void updateOcrConfig({ skipCls })}
                    ariaLabel="跳过 180° 方向分类"
                  />
                </div>
              </div>
            )}

            {loading ? (
              <div className="win-ocr-empty">正在加载运行时清单...</div>
            ) : !hasAnyRuntime ? (
              <div className="win-ocr-empty">
                <AlertCircle size={14} />
                <span>
                  {manifestError
                    ? `清单获取失败：${manifestError}`
                    : "当前平台暂无可用运行时"}
                </span>
              </div>
            ) : (
              <div className="win-ocr-pkg-list">
                {group.runtimes.map((rt) => renderRuntimeCard(rt, group))}
                {group.extraInstalledRuntimes.map((rt) =>
                  renderLocalRuntimeCard(rt, group)
                )}
              </div>
            )}
          </SettingsCard>
        );
      })}

      {/* 模型选择与管理弹窗 */}
      {modelModal && modalGroup && (
        <div
          className="win-runtime-modal-backdrop"
          onClick={() => setModelModal(null)}
        >
          <div
            className="win-runtime-modal"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="win-runtime-modal-header">
              <div className="win-runtime-modal-title">
                <HardDrive size={15} />
                <span>{modelModal.runtimeName} · 模型管理</span>
              </div>
              <button
                type="button"
                className="win-icon-btn-subtle"
                aria-label="关闭"
                onClick={() => setModelModal(null)}
              >
                <X size={15} />
              </button>
            </div>

            <div className="win-runtime-modal-body">
              {modelModal.capability === "ocr" && capabilities && (
                <div
                  className="win-ocr-pkg-desc"
                  style={{ marginBottom: 10 }}
                  title={capabilities.recommendationReason}
                >
                  {capabilities.gpuAvailable && capabilities.gpuName
                    ? `本机检测到硬件 GPU（${capabilities.gpuName}），推荐使用 ${capabilities.recommendedModelId}。`
                    : `当前以 CPU 推理为主，推荐使用轻量模型 ${capabilities.recommendedModelId} 以兼顾响应速度。`}
                </div>
              )}
              {modalModels.length === 0 && modalLocalModels.length === 0 ? (
                <div className="win-ocr-empty">
                  <AlertCircle size={14} />
                  <span>暂无可用模型</span>
                </div>
              ) : (
                <div className="win-runtime-models-list">
                  {modalModels.map((pkg) => {
                    const key = `${pkg.category}:${pkg.id}`;
                    const installed = installedByKey.get(key);
                    const isThisInstalling =
                      installingId === key ||
                      (progress?.packageId === pkg.id &&
                        progress?.category === pkg.category &&
                        progress.phase !== "done");
                    const isActiveModel =
                      modelModal.capability === "ocr" &&
                      Boolean(installed) &&
                      effectiveOcrModelId === pkg.id;
                    const hasUpdate = Boolean(
                      installed && installed.version !== pkg.version
                    );
                    const totalSize = calcPackageSizeBytes(pkg);
                    const activeProgress =
                      progress &&
                      progress.packageId === pkg.id &&
                      progress.category === pkg.category
                        ? progress
                        : null;

                    return (
                      <div key={key} className="win-runtime-model-row">
                        <div className="win-ocr-pkg-top">
                          <div className="win-ocr-pkg-info">
                            <div className="win-custom-row-title-line">
                              <span className="win-custom-row-title">{pkg.name}</span>
                              <span className="win-tag-pill">v{pkg.version}</span>
                              {totalSize > 0 && (
                                <span className="win-tag-pill">
                                  {formatBytes(totalSize)}
                                </span>
                              )}
                              {installed && (
                                <span className="win-ocr-badge is-installed">
                                  <Check size={11} />
                                  {hasUpdate ? `v${installed.version}` : "已安装"}
                                </span>
                              )}
                              {modelModal.capability === "ocr" &&
                                capabilities?.recommendedModelId === pkg.id && (
                                  <span
                                    className="win-tag-pill"
                                    title={capabilities.recommendationReason}
                                  >
                                    本机推荐
                                  </span>
                                )}
                              {isActiveModel && (
                                <span className="win-ocr-badge is-active-model">
                                  当前
                                </span>
                              )}
                            </div>
                            {pkg.description && (
                              <div className="win-ocr-pkg-desc">{pkg.description}</div>
                            )}
                          </div>

                          <div className="win-custom-row-actions">
                            {modelModal.capability === "ocr" &&
                              installed &&
                              !isActiveModel && (
                                <button
                                  type="button"
                                  className="win-btn-secondary"
                                  disabled={isBusy}
                                  onClick={() =>
                                    void updateOcrConfig({ modelId: pkg.id })
                                  }
                                >
                                  使用
                                </button>
                              )}

                            {(!installed || hasUpdate) && (
                              <button
                                type="button"
                                className="win-btn-primary"
                                disabled={isBusy}
                                onClick={() => void installSinglePackage(pkg)}
                              >
                                {isThisInstalling ? (
                                  <>
                                    <Loader2 size={13} className="win-spin" />
                                    <span>下载中</span>
                                  </>
                                ) : (
                                  <>
                                    <Download size={13} />
                                    <span>{hasUpdate ? "更新" : "下载"}</span>
                                  </>
                                )}
                              </button>
                            )}

                            {installed &&
                              (confirmRemoveKey === key ? (
                                <div className="win-ocr-confirm-group">
                                  <button
                                    type="button"
                                    className="win-btn-warn"
                                    disabled={removingKey === key}
                                    onClick={() =>
                                      void handleRemovePackage(
                                        pkg.category,
                                        pkg.id,
                                        pkg.name
                                      )
                                    }
                                  >
                                    {removingKey === key ? "卸载中..." : "确认"}
                                  </button>
                                  <button
                                    type="button"
                                    className="win-btn-secondary"
                                    onClick={() => setConfirmRemoveKey(null)}
                                  >
                                    取消
                                  </button>
                                </div>
                              ) : (
                                <button
                                  type="button"
                                  className="win-icon-btn-subtle"
                                  title="卸载"
                                  disabled={isBusy}
                                  onClick={() => setConfirmRemoveKey(key)}
                                >
                                  <Trash2 size={14} />
                                </button>
                              ))}
                          </div>
                        </div>
                        {activeProgress && renderProgressBox(activeProgress)}
                      </div>
                    );
                  })}

                  {modalLocalModels.map((item) => {
                    const key = `${item.category}:${item.id}`;
                    const isActiveModel =
                      modelModal.capability === "ocr" && effectiveOcrModelId === item.id;
                    return (
                      <div key={key} className="win-runtime-model-row">
                        <div className="win-ocr-pkg-top">
                          <div className="win-ocr-pkg-info">
                            <div className="win-custom-row-title-line">
                              <span className="win-custom-row-title">{item.id}</span>
                              <span className="win-tag-pill">v{item.version}</span>
                              <span className="win-ocr-badge is-installed">本地</span>
                              {isActiveModel && (
                                <span className="win-ocr-badge is-active-model">
                                  当前
                                </span>
                              )}
                            </div>
                          </div>
                          <div className="win-custom-row-actions">
                            {modelModal.capability === "ocr" && !isActiveModel && (
                              <button
                                type="button"
                                className="win-btn-secondary"
                                disabled={isBusy}
                                onClick={() =>
                                  void updateOcrConfig({ modelId: item.id })
                                }
                              >
                                使用
                              </button>
                            )}
                            <button
                              type="button"
                              className="win-icon-btn-subtle"
                              title="卸载"
                              disabled={isBusy}
                              onClick={() =>
                                void handleRemovePackage(
                                  item.category,
                                  item.id,
                                  item.id
                                )
                              }
                            >
                              <Trash2 size={14} />
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </>
  );
};
