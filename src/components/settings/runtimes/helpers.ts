import type {
  InstalledRuntimePackage,
  OcrConfig,
  OcrProviderMode,
  RuntimePackageSpec,
} from "../../../types/config";

export const DEFAULT_OCR_CONFIG: OcrConfig = {
  provider: "auto",
  modelId: "",
  idleTimeoutSeconds: 90,
  skipCls: true,
};

export const PROVIDER_OPTIONS: Array<{ value: OcrProviderMode; label: string }> = [
  { value: "auto", label: "自动" },
  { value: "rapidocr", label: "RapidOCR" },
  { value: "system", label: "系统原生" },
];

export const IDLE_TIMEOUT_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 0, label: "立即" },
  { value: 30, label: "30 秒" },
  { value: 90, label: "90 秒" },
  { value: 300, label: "5 分钟" },
];

export const CAPABILITY_TITLES: Record<string, string> = {
  ocr: "文字识别（OCR）",
  tts: "语音合成（TTS）",
  stt: "语音识别（STT）",
  asr: "语音识别（ASR）",
  embedding: "语义向量（Embedding）",
  llm: "本地大模型（LLM）",
  ffmpeg: "音视频处理（FFmpeg）",
};

export interface CapabilityGroupData {
  capability: string;
  runtimeCategory: string;
  modelCategory: string;
  runtimes: RuntimePackageSpec[];
  extraInstalledRuntimes: InstalledRuntimePackage[];
  models: RuntimePackageSpec[];
  extraInstalledModels: InstalledRuntimePackage[];
}

export interface ModelModalState {
  capability: string;
  runtimeName: string;
  runtimeMeta?: Record<string, unknown>;
}

export function getCapabilityTitle(cap: string): string {
  const norm = cap.toLowerCase();
  return CAPABILITY_TITLES[norm] ?? `${cap.toUpperCase()} 运行时`;
}

export function parseCategoryCapability(category: string): {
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

export function formatBytes(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function calcPackageSizeBytes(pkg: RuntimePackageSpec): number {
  return pkg.files.reduce((sum, f) => sum + (f.sizeBytes ?? 0), 0);
}

export function phaseLabel(phase: string): string {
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

export function matchesPlatform(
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

export function modelMatchesRuntime(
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
