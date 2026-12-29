import type { HttpFetchOptions, RuntimeInvokeOptions } from "./index";

export type LukitStreamMode = "text" | "sse" | "ndjson" | "base64";

export type LukitStreamEvent =
  | {
      streamId: string;
      kind: "chunk";
      seq: number;
      data: string;
      isBase64?: boolean;
      event?: string | null;
      id?: string | null;
      json?: unknown;
    }
  | {
      streamId: string;
      kind: "progress";
      seq: number;
      data?: string;
      percent?: number;
      message?: string;
      meta?: unknown;
      json?: unknown;
    }
  | {
      streamId: string;
      kind: "done";
      result?: unknown;
      totalBytes?: number;
    }
  | {
      streamId: string;
      kind: "error";
      error: string;
      code?: string;
    };

export interface HttpFetchStreamOptions extends Omit<HttpFetchOptions, "responseType"> {
  /** 流式解码模式："text"（默认，UTF-8 边界安全）| "sse" | "ndjson" | "base64" */
  mode?: LukitStreamMode;
  /** 单条流最大接收字节数（默认 32 MiB，上限 128 MiB） */
  maxBytes?: number;
  /** 帧间空闲超时（毫秒，默认 30000，范围 1000..120000） */
  idleTimeoutMs?: number;
  /** 流总时长上限（毫秒，默认 600000，范围 5000..1800000） */
  totalTimeoutMs?: number;
  /** 可选标准 AbortSignal，触发时自动向宿主发送 stream.cancel */
  signal?: AbortSignal;
}

export interface HttpFetchStreamOpenResult {
  streamId: string;
  ok: boolean;
  status: number;
  headers: Record<string, string>;
}

export interface RuntimeInvokeStreamOptions extends Omit<RuntimeInvokeOptions, "timeoutMs"> {
  /** 帧间空闲超时（毫秒，默认 30000，范围 1000..120000） */
  idleTimeoutMs?: number;
  /** 流总时长上限（毫秒，默认 600000，范围 5000..1800000） */
  totalTimeoutMs?: number;
  /** 可选标准 AbortSignal，触发时自动向宿主发送 stream.cancel */
  signal?: AbortSignal;
}

export interface RuntimeInvokeStreamOpenResult {
  streamId: string;
}

/** 支持 `for await (const ev of stream)` 与 `.cancel()` 的零依赖流式句柄 */
export interface LukitStreamHandle<TMeta = { streamId: string }>
  extends AsyncIterable<LukitStreamEvent> {
  readonly meta: Promise<TMeta>;
  readonly streamId: Promise<string>;
  cancel(): Promise<boolean>;
}
