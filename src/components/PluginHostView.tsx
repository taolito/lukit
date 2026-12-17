import React, { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, ShieldCheck } from "lucide-react";
import type { PluginSession } from "../types/search";

interface PluginHostViewProps {
  session: PluginSession;
  onBack: () => void;
}

interface PluginInvokeMessage {
  type: "lukit:invoke";
  reqId: number;
  action: string;
  payload?: unknown;
}

interface PluginEscapeMessage {
  type: "lukit:escape";
}

export const PluginHostView: React.FC<PluginHostViewProps> = ({
  session,
  onBack,
}) => {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);

  useEffect(() => {
    const handleMessage = async (event: MessageEvent) => {
      // 仅接收当前沙箱 iframe 发出的消息
      if (event.source !== iframeRef.current?.contentWindow) return;
      const data = event.data as PluginInvokeMessage | PluginEscapeMessage | null;
      if (!data || typeof data !== "object") return;

      if (data.type === "lukit:escape") {
        onBack();
        return;
      }

      if (data.type === "lukit:invoke") {
        try {
          // pluginId 由宿主强绑定，不信任沙箱内上报的身份，Rust 网关二次校验 manifest 权限
          const result = await invoke<unknown>("plugin_invoke", {
            pluginId: session.pluginId,
            action: data.action,
            payload: data.payload ?? {},
          });
          iframeRef.current?.contentWindow?.postMessage(
            { type: "lukit:response", reqId: data.reqId, ok: true, data: result },
            "*"
          );
        } catch (err) {
          iframeRef.current?.contentWindow?.postMessage(
            {
              type: "lukit:response",
              reqId: data.reqId,
              ok: false,
              error: String(err),
            },
            "*"
          );
        }
      }
    };

    window.addEventListener("message", handleMessage);
    return () => window.removeEventListener("message", handleMessage);
  }, [session.pluginId, onBack]);

  return (
    <div className="plugin-host">
      <header className="store-header" data-tauri-drag-region>
        <button className="icon-btn" onClick={onBack} title="返回搜索 (Esc)">
          <ArrowLeft size={16} />
          <span>返回</span>
        </button>

        <div className="plugin-host-title">
          <span>{session.name}</span>
          <span className="pill-badge">v{session.version}</span>
        </div>

        <div
          className="plugin-perm-pill"
          title={`已声明权限: ${session.permissions.join(", ") || "无"}`}
        >
          <ShieldCheck size={13} />
          <span>{session.permissions.length} 项权限</span>
        </div>
      </header>

      <iframe
        ref={iframeRef}
        className="plugin-sandbox-frame"
        title={session.name}
        src={session.entryUrl}
        sandbox="allow-scripts allow-forms allow-same-origin"
      />
    </div>
  );
};
