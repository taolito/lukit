import React from "react";
import {
  Check,
  Download,
  HardDrive,
  Loader2,
  Pause,
  Play,
  SlidersHorizontal,
  Sparkles,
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
  phaseLabel,
  type CapabilityGroupData,
  type ModelModalState,
} from "./helpers";

export interface RuntimeProgressBoxProps {
  evt: RuntimeInstallProgressEvent;
  onPause: (evt: RuntimeInstallProgressEvent) => void;
  onResume: (evt: RuntimeInstallProgressEvent) => void;
  onCancel: (evt: RuntimeInstallProgressEvent) => void;
}

export const RuntimeProgressBox: React.FC<RuntimeProgressBoxProps> = ({
  evt,
  onPause,
  onResume,
  onCancel,
}) => {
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
                onClick={() => (isPaused ? onResume(evt) : onPause(evt))}
              >
                {isPaused ? <Play size={11} /> : <Pause size={11} />}
                <span>{isPaused ? "继续" : "暂停"}</span>
              </button>
              <button
                type="button"
                className="win-progress-ctrl-btn is-cancel"
                title="取消下载"
                onClick={() => onCancel(evt)}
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

interface CompactModelBarProps {
  capability: string;
  runtimeName: string;
  runtimeMeta: Record<string, unknown> | undefined;
  matchingModels: RuntimePackageSpec[];
  matchingLocalModels: InstalledRuntimePackage[];
  installedByKey: Map<string, InstalledRuntimePackage>;
  progress: RuntimeInstallProgressEvent | null;
  effectiveOcrModelId: string;
  isBusy: boolean;
  onUpdateOcrConfig: (patch: Partial<OcrConfig>) => Promise<void>;
  onOpenModelModal: (state: ModelModalState) => void;
  onPauseDownload: (evt: RuntimeInstallProgressEvent) => void;
  onResumeDownload: (evt: RuntimeInstallProgressEvent) => void;
  onCancelDownload: (evt: RuntimeInstallProgressEvent) => void;
}

// 紧凑单行模型控制条（仅在“该运行时存在关联模型 且 运行时已安装”时显示）
const CompactModelBar: React.FC<CompactModelBarProps> = ({
  capability,
  runtimeName,
  runtimeMeta,
  matchingModels,
  matchingLocalModels,
  installedByKey,
  progress,
  effectiveOcrModelId,
  isBusy,
  onUpdateOcrConfig,
  onOpenModelModal,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
}) => {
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
                  void onUpdateOcrConfig({ modelId: e.target.value });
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
            onOpenModelModal({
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
      {activeModelProgress && (
        <RuntimeProgressBox
          evt={activeModelProgress}
          onPause={onPauseDownload}
          onResume={onResumeDownload}
          onCancel={onCancelDownload}
        />
      )}
    </div>
  );
};

interface SharedRuntimeCardProps {
  group: CapabilityGroupData;
  installedByKey: Map<string, InstalledRuntimePackage>;
  progress: RuntimeInstallProgressEvent | null;
  effectiveOcrModelId: string;
  isBusy: boolean;
  confirmRemoveKey: string | null;
  removingKey: string | null;
  onSetConfirmRemoveKey: (key: string | null) => void;
  onRemovePackage: (
    category: string,
    packageId: string,
    label: string
  ) => Promise<void>;
  onUpdateOcrConfig: (patch: Partial<OcrConfig>) => Promise<void>;
  onOpenModelModal: (state: ModelModalState) => void;
  onPauseDownload: (evt: RuntimeInstallProgressEvent) => void;
  onResumeDownload: (evt: RuntimeInstallProgressEvent) => void;
  onCancelDownload: (evt: RuntimeInstallProgressEvent) => void;
}

export interface RuntimePackageCardProps extends SharedRuntimeCardProps {
  pkg: RuntimePackageSpec;
  capabilities: OcrCapabilities | null;
  installingId: string | null;
  batchInstallingKey: string | null;
  onInstallSinglePackage: (pkg: RuntimePackageSpec) => Promise<void>;
  onInstallWithRecommendedModel: (
    runtimePkg: RuntimePackageSpec,
    recommendedModel: RuntimePackageSpec | null
  ) => Promise<void>;
}

export const RuntimePackageCard: React.FC<RuntimePackageCardProps> = ({
  pkg,
  group,
  capabilities,
  installedByKey,
  installingId,
  batchInstallingKey,
  progress,
  effectiveOcrModelId,
  isBusy,
  confirmRemoveKey,
  removingKey,
  onSetConfirmRemoveKey,
  onInstallSinglePackage,
  onInstallWithRecommendedModel,
  onRemovePackage,
  onUpdateOcrConfig,
  onOpenModelModal,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
}) => {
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
    <div className="win-runtime-card">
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
                void onInstallWithRecommendedModel(pkg, recommendedModel)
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
              onClick={() => void onInstallSinglePackage(pkg)}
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
                    void onRemovePackage(pkg.category, pkg.id, pkg.name)
                  }
                >
                  {removingKey === key ? "卸载中..." : "确认卸载"}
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

      {installed && supportsModels && (
        <CompactModelBar
          capability={group.capability}
          runtimeName={pkg.name}
          runtimeMeta={pkg.meta}
          matchingModels={matchingModels}
          matchingLocalModels={matchingLocalModels}
          installedByKey={installedByKey}
          progress={progress}
          effectiveOcrModelId={effectiveOcrModelId}
          isBusy={isBusy}
          onUpdateOcrConfig={onUpdateOcrConfig}
          onOpenModelModal={onOpenModelModal}
          onPauseDownload={onPauseDownload}
          onResumeDownload={onResumeDownload}
          onCancelDownload={onCancelDownload}
        />
      )}
    </div>
  );
};

export interface LocalRuntimePackageCardProps extends SharedRuntimeCardProps {
  item: InstalledRuntimePackage;
}

export const LocalRuntimePackageCard: React.FC<LocalRuntimePackageCardProps> = ({
  item,
  group,
  installedByKey,
  progress,
  effectiveOcrModelId,
  isBusy,
  confirmRemoveKey,
  removingKey,
  onSetConfirmRemoveKey,
  onRemovePackage,
  onUpdateOcrConfig,
  onOpenModelModal,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
}) => {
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
    <div className="win-runtime-card">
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
                  void onRemovePackage(item.category, item.id, item.id)
                }
              >
                {removingKey === key ? "卸载中..." : "确认卸载"}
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
          )}
        </div>
      </div>

      {supportsModels && (
        <CompactModelBar
          capability={group.capability}
          runtimeName={item.id}
          runtimeMeta={item.meta}
          matchingModels={matchingModels}
          matchingLocalModels={matchingLocalModels}
          installedByKey={installedByKey}
          progress={progress}
          effectiveOcrModelId={effectiveOcrModelId}
          isBusy={isBusy}
          onUpdateOcrConfig={onUpdateOcrConfig}
          onOpenModelModal={onOpenModelModal}
          onPauseDownload={onPauseDownload}
          onResumeDownload={onResumeDownload}
          onCancelDownload={onCancelDownload}
        />
      )}
    </div>
  );
};
