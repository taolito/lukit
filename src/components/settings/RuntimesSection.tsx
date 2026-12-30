import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AlertCircle,
  Cpu,
  RefreshCw,
  ScanText,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import type {
  AppInfo,
  InstalledRuntimePackage,
  LukitConfig,
  OcrCapabilities,
  OcrConfig,
  RuntimeInstallProgressEvent,
  RuntimePackageSpec,
  RuntimesManifestDocument,
} from "../../types/config";
import { InlineBanner, SettingsCard, WinToggleSwitch } from "./FluentControls";
import {
  DEFAULT_OCR_CONFIG,
  calcPackageSizeBytes,
  getCapabilityTitle,
  matchesPlatform,
  parseCategoryCapability,
  type CapabilityGroupData,
  type ModelModalState,
} from "./runtimes/helpers";
import { OcrEngineControls } from "./runtimes/OcrEngineControls";
import {
  LocalRuntimePackageCard,
  RuntimePackageCard,
} from "./runtimes/RuntimePackageCard";
import { RuntimeModelModal } from "./runtimes/RuntimeModelModal";

export interface RuntimesSectionProps {
  config: LukitConfig;
  appInfo: AppInfo | null;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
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
    async (
      runtimePkg: RuntimePackageSpec,
      recommendedModel: RuntimePackageSpec | null
    ) => {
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

  const handleCloseModelModal = useCallback(() => {
    setModelModal(null);
  }, []);

  const modalGroup = modelModal
    ? capabilityGroups.find((g) => g.capability === modelModal.capability) ?? null
    : null;

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">本地运行时</h2>
          <p className="win-pane-subtitle">
            管理插件共享的本地运行时、OCR 引擎与离线模型组件
          </p>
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
      </header>

      {actionNotice && (
        <InlineBanner
          tone="success"
          message={actionNotice}
          onDismiss={() => setActionNotice(null)}
        />
      )}
      {actionError && (
        <InlineBanner
          tone="error"
          message={actionError}
          onDismiss={() => setActionError(null)}
        />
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
            settingId={isOcr ? "runtimes-ocr" : undefined}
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
              <OcrEngineControls
                capabilities={capabilities}
                ocrCfg={ocrCfg}
                stoppingSidecar={stoppingSidecar}
                onUpdateOcrConfig={updateOcrConfig}
                onShutdownSidecar={handleShutdownSidecar}
              />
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
                {group.runtimes.map((rt) => (
                  <RuntimePackageCard
                    key={`${rt.category}:${rt.id}`}
                    pkg={rt}
                    group={group}
                    capabilities={capabilities}
                    installedByKey={installedByKey}
                    installingId={installingId}
                    batchInstallingKey={batchInstallingKey}
                    progress={progress}
                    effectiveOcrModelId={effectiveOcrModelId}
                    isBusy={isBusy}
                    confirmRemoveKey={confirmRemoveKey}
                    removingKey={removingKey}
                    onSetConfirmRemoveKey={setConfirmRemoveKey}
                    onInstallSinglePackage={installSinglePackage}
                    onInstallWithRecommendedModel={
                      handleInstallRuntimeWithRecommendedModel
                    }
                    onRemovePackage={handleRemovePackage}
                    onUpdateOcrConfig={updateOcrConfig}
                    onOpenModelModal={setModelModal}
                    onPauseDownload={handlePauseDownload}
                    onResumeDownload={handleResumeDownload}
                    onCancelDownload={handleCancelDownload}
                  />
                ))}
                {group.extraInstalledRuntimes.map((rt) => (
                  <LocalRuntimePackageCard
                    key={`${rt.category}:${rt.id}`}
                    item={rt}
                    group={group}
                    installedByKey={installedByKey}
                    progress={progress}
                    effectiveOcrModelId={effectiveOcrModelId}
                    isBusy={isBusy}
                    confirmRemoveKey={confirmRemoveKey}
                    removingKey={removingKey}
                    onSetConfirmRemoveKey={setConfirmRemoveKey}
                    onRemovePackage={handleRemovePackage}
                    onUpdateOcrConfig={updateOcrConfig}
                    onOpenModelModal={setModelModal}
                    onPauseDownload={handlePauseDownload}
                    onResumeDownload={handleResumeDownload}
                    onCancelDownload={handleCancelDownload}
                  />
                ))}
              </div>
            )}
          </SettingsCard>
        );
      })}

      {modelModal && modalGroup && (
        <RuntimeModelModal
          modelModal={modelModal}
          modalGroup={modalGroup}
          capabilities={capabilities}
          installedByKey={installedByKey}
          installingId={installingId}
          progress={progress}
          effectiveOcrModelId={effectiveOcrModelId}
          isBusy={isBusy}
          confirmRemoveKey={confirmRemoveKey}
          removingKey={removingKey}
          onClose={handleCloseModelModal}
          onSetConfirmRemoveKey={setConfirmRemoveKey}
          onUpdateOcrConfig={updateOcrConfig}
          onInstallSinglePackage={installSinglePackage}
          onRemovePackage={handleRemovePackage}
          onPauseDownload={handlePauseDownload}
          onResumeDownload={handleResumeDownload}
          onCancelDownload={handleCancelDownload}
        />
      )}
    </>
  );
};
