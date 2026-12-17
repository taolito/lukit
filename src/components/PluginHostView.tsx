import React, { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PluginSession } from "../types/search";

interface PluginHostViewProps {
  session: PluginSession;
  pluginInput: string;
  resolvedTheme: "dark" | "light";
  material: "mica" | "acrylic";
  onBack: () => void;
  onNotify: (message: string, ms?: number) => void;
}

interface PluginInvokeMessage {
  type: "lukit:invoke";
  reqId: number;
  action: string;
  payload?: Record<string, unknown>;
}

interface PluginEscapeMessage {
  type: "lukit:escape";
}

export const PluginHostView: React.FC<PluginHostViewProps> = ({
  session,
  pluginInput,
  resolvedTheme,
  material,
  onBack,
  onNotify,
}) => {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const loadedRef = useRef(false);

  const getThemeInfo = () => {
    const accent =
      getComputedStyle(document.documentElement)
        .getPropertyValue("--accent")
        .trim() || (resolvedTheme === "dark" ? "#68c6f8" : "#0b66c3");
    return {
      theme: resolvedTheme,
      resolvedTheme,
      material,
      accent,
    };
  };

  const postToSandbox = (payload: unknown) => {
    iframeRef.current?.contentWindow?.postMessage(payload, "*");
  };

  useEffect(() => {
    const handleMessage = async (event: MessageEvent) => {
      if (event.source !== iframeRef.current?.contentWindow) return;
      const data = event.data as PluginInvokeMessage | PluginEscapeMessage | null;
      if (!data || typeof data !== "object") return;

      if (data.type === "lukit:escape") {
        onBack();
        return;
      }

      if (data.type === "lukit:invoke") {
        // 宿主前端直接处理的轻量 UI 能力（无需 IPC 往返）
        if (data.action === "ui.notify") {
          const msg =
            typeof data.payload?.message === "string"
              ? data.payload.message.trim()
              : "";
          const durationMs =
            typeof data.payload?.durationMs === "number"
              ? Math.max(800, Math.min(8000, data.payload.durationMs))
              : 2800;
          if (msg) {
            onNotify(msg, durationMs);
          }
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: { ok: true },
          });
          return;
        }

        if (data.action === "theme.get") {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: getThemeInfo(),
          });
          return;
        }

        try {
          const result = await invoke<unknown>("plugin_invoke", {
            pluginId: session.pluginId,
            action: data.action,
            payload: data.payload ?? {},
          });
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: result,
          });
        } catch (err) {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: false,
            error: String(err),
          });
        }
      }
    };

    window.addEventListener("message", handleMessage);
    return () => window.removeEventListener("message", handleMessage);
  }, [session.pluginId, onBack, onNotify, resolvedTheme, material]);

  useEffect(() => {
    if (!loadedRef.current) return;
    postToSandbox({ type: "lukit:input", value: pluginInput });
  }, [pluginInput]);

  useEffect(() => {
    if (!loadedRef.current) return;
    postToSandbox({ type: "lukit:theme", ...getThemeInfo() });
  }, [resolvedTheme, material]);

  return (
    <div className="plugin-host">
      <iframe
        ref={iframeRef}
        className="plugin-sandbox-frame"
        title={session.name}
        src={session.entryUrl}
        sandbox="allow-scripts allow-forms allow-same-origin allow-downloads"
        onLoad={() => {
          loadedRef.current = true;
          postToSandbox({ type: "lukit:theme", ...getThemeInfo() });
          if (pluginInput) {
            postToSandbox({ type: "lukit:input", value: pluginInput });
          }
        }}
      />
    </div>
  );
};
