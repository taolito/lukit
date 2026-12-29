/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（TypeScript）
 *
 * 零外部依赖，封装与 Lukit 宿主（PluginHostView + Rust 权限网关）之间的
 * postMessage 通信协议，完整覆盖 P0 / P1 / P2-P3 全部宿主能力。
 */

export type * from "./src/types/index";
export type {
  LukitMediaFileItem,
  LukitOpenFilesEvent,
  LukitFileDropEvent,
  LukitFsDirChangedEvent,
} from "./src/client/events.js";

import type {
  LukitClientOptions,
  StandaloneWindowContext,
} from "./src/types/index";
import {
  createInvokeTransport,
  createPostToHost,
  getStandaloneWindowContext,
  sendEscapeToHost,
} from "./src/client/standalone.js";
import { createClientEvents } from "./src/client/events.js";
import { createCoreNamespaces } from "./src/client/namespacesCore.js";
import { createMediaNamespaces } from "./src/client/namespacesMedia.js";

export const LUKIT_PROTOCOL_VERSION = 2 as const;

/**
 * 创建强类型的 Lukit 插件客户端实例。
 */
export function createLukitClient(options: LukitClientOptions = {}) {
  const defaultTimeoutMs = options.defaultTimeoutMs ?? 30_000;
  const bindEscapeKey = options.bindEscapeKey ?? true;

  const postToHost = createPostToHost(LUKIT_PROTOCOL_VERSION);
  const transport = createInvokeTransport({ defaultTimeoutMs, postToHost });
  const events = createClientEvents({
    protocolVersion: LUKIT_PROTOCOL_VERSION,
    onResponse: transport.handleResponse,
  });

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      sendEscapeToHost(postToHost);
    }
  };

  if (typeof window !== "undefined") {
    window.addEventListener("message", events.onMessage);
    if (bindEscapeKey) {
      window.addEventListener("keydown", onKeyDown);
    }
  }

  const coreNamespaces = createCoreNamespaces({
    invoke: transport.invoke,
    postToHost,
    getLastAppliedInputRev: events.getLastAppliedInputRev,
    onInput: events.subscriptions.onInput,
    onInputSubmit: events.onInputSubmit,
    onInputKeyDown: events.onInputKeyDown,
    onStreamEvent: events.subscriptions.onStreamEvent,
  });

  const mediaNamespaces = createMediaNamespaces(transport.invoke);

  return {
    invoke: transport.invoke,

    /** 获取当前运行上下文（停靠 iframe 还是独立窗口） */
    getWindowContext(): StandaloneWindowContext {
      return getStandaloneWindowContext(events.getLastEnterEvent());
    },

    /** 通知宿主退出当前插件并返回主搜索框（在独立窗口内则关闭当前独立窗口） */
    escape() {
      sendEscapeToHost(postToHost);
    },

    ...events.subscriptions,

    /** 释放监听器（单页插件卸载时调用） */
    dispose() {
      if (typeof window !== "undefined") {
        window.removeEventListener("message", events.onMessage);
        if (bindEscapeKey) {
          window.removeEventListener("keydown", onKeyDown);
        }
      }
      transport.rejectAllPending("Lukit client disposed");
      events.clearAll();
    },

    ...coreNamespaces,
    ...mediaNamespaces,
  };
}

export type LukitClient = ReturnType<typeof createLukitClient>;
