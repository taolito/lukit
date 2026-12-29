import React, { useEffect, useMemo } from "react";
import {
  AlertCircle,
  Check,
  Download,
  HardDrive,
  Loader2,
  Trash2,
  X,
} from "lucide-react";
import type {
  InstalledRuntimePackage,
  OcrCapabilities,
  OcrConfig,
  RuntimeInstallProgressEvent,
  RuntimePackageSpec,
} from "../../../types/config";
import {
  calcPackageSizeBytes,
  formatBytes,
  modelMatchesRuntime,
  type CapabilityGroupData,
  type ModelModalState,
} from "./helpers";
import { RuntimeProgressBox } from "./RuntimePackageCard";

export interface RuntimeModelModalProps {
  modelModal: ModelModalState;
  modalGroup: CapabilityGroupData;
  capabilities: OcrCapabilities | null;
  installedByKey: Map<string, InstalledRuntimePackage>;
  installingId: string | null;
  progress: RuntimeInstallProgressEvent | null;
  effectiveOcrModelId: string;
  isBusy: boolean;
  confirmRemoveKey: string | null;
  removingKey: string | null;
  onClose: () => void;
  onSetConfirmRemoveKey: (key: string | null) => void;
  onUpdateOcrConfig: (patch: Partial<OcrConfig>) => Promise<void>;
  onInstallSinglePackage: (pkg: RuntimePackageSpec) => Promise<void>;
  onRemovePackage: (
    category: string,
    packageId: string,
    label: string
  ) => Promise<void>;
  onPauseDownload: (evt: RuntimeInstallProgressEvent) => void;
  onResumeDownload: (evt: RuntimeInstallProgressEvent) => void;
  onCancelDownload: (evt: RuntimeInstallProgressEvent) => void;
}

export const RuntimeModelModal: React.FC<RuntimeModelModalProps> = ({
  modelModal,
  modalGroup,
  capabilities,
  installedByKey,
  installingId,
  progress,
  effectiveOcrModelId,
  isBusy,
  confirmRemoveKey,
  removingKey,
  onClose,
  onSetConfirmRemoveKey,
  onUpdateOcrConfig,
  onInstallSinglePackage,
  onRemovePackage,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
}) => {
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onClose]);

  const modalModels = useMemo(() => {
    return modalGroup.models.filter((m) =>
      modelMatchesRuntime(m, { meta: modelModal.runtimeMeta })
    );
  }, [modelModal.runtimeMeta, modalGroup.models]);

  const modalLocalModels = useMemo(() => {
    return modalGroup.extraInstalledModels.filter((m) =>
      modelMatchesRuntime(m, { meta: modelModal.runtimeMeta })
    );
  }, [modelModal.runtimeMeta, modalGroup.extraInstalledModels]);

  return (
    <div className="win-runtime-modal-backdrop" onClick={onClose}>
      <div className="win-runtime-modal" onClick={(e) => e.stopPropagation()}>
        <div className="win-runtime-modal-header">
          <div className="win-runtime-modal-title">
            <HardDrive size={15} />
            <span>{modelModal.runtimeName} · 模型管理</span>
          </div>
          <button
            type="button"
            className="win-icon-btn-subtle"
            aria-label="关闭"
            onClick={onClose}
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
                                void onUpdateOcrConfig({ modelId: pkg.id })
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
                            onClick={() => void onInstallSinglePackage(pkg)}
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
                                  void onRemovePackage(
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
                                onClick={() => onSetConfirmRemoveKey(null)}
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
                              onClick={() => onSetConfirmRemoveKey(key)}
                            >
                              <Trash2 size={14} />
                            </button>
                          ))}
                      </div>
                    </div>
                    {activeProgress && (
                      <RuntimeProgressBox
                        evt={activeProgress}
                        onPause={onPauseDownload}
                        onResume={onResumeDownload}
                        onCancel={onCancelDownload}
                      />
                    )}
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
                              void onUpdateOcrConfig({ modelId: item.id })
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
                            void onRemovePackage(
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
  );
};
