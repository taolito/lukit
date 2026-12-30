import React, { useMemo } from "react";
import { Power } from "lucide-react";
import type { OcrCapabilities, OcrConfig } from "../../../types/config";
import { SegmentedControl, WinToggleSwitch } from "../FluentControls";
import { IDLE_TIMEOUT_OPTIONS, PROVIDER_OPTIONS } from "./helpers";

export interface OcrEngineControlsProps {
  capabilities: OcrCapabilities | null;
  ocrCfg: OcrConfig;
  stoppingSidecar: boolean;
  onUpdateOcrConfig: (patch: Partial<OcrConfig>) => Promise<void>;
  onShutdownSidecar: () => Promise<void>;
}

export const OcrEngineControls: React.FC<OcrEngineControlsProps> = ({
  capabilities,
  ocrCfg,
  stoppingSidecar,
  onUpdateOcrConfig,
  onShutdownSidecar,
}) => {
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

  return (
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
              onClick={() => void onShutdownSidecar()}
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
          onChange={(provider) => void onUpdateOcrConfig({ provider })}
        />
      </div>

      {ocrCfg.provider !== "system" && (
        <div className="win-ocr-nested-children">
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
                void onUpdateOcrConfig({ idleTimeoutSeconds })
              }
            />
          </div>

          <div className="win-ocr-sub-row">
            <div className="win-custom-row-title">跳过 180° 方向分类</div>
            <WinToggleSwitch
              checked={ocrCfg.skipCls}
              onChange={(skipCls) => void onUpdateOcrConfig({ skipCls })}
              ariaLabel="跳过 180° 方向分类"
            />
          </div>
        </div>
      )}
    </div>
  );
};
