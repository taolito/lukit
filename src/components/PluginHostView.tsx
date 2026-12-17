import React, { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PluginSession } from "../types/search";

interface PluginHostViewProps {
  session: PluginSession;
  pluginInput: string;
  resolvedTheme: "dark" | "light";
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
  pluginInput,
  resolvedTheme,
  onBack,
}) => {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const loadedRef = useRef(false);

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
  }, [session.pluginId, onBack]);

  useEffect(() => {
    if (!loadedRef.current) return;
    postToSandbox({ type: "lukit:input", value: pluginInput });
  }, [pluginInput]);

  useEffect(() => {
    if (!loadedRef.current) return;
    postToSandbox({ type: "lukit:theme", theme: resolvedTheme });
  }, [resolvedTheme]);

  return (
    <div className="plugin-host">
      <iframe
        ref={iframeRef}
        className="plugin-sandbox-frame"
        title={session.name}
        src={session.entryUrl}
        sandbox="allow-scripts allow-forms allow-same-origin"
        onLoad={() => {
          loadedRef.current = true;
          postToSandbox({ type: "lukit:theme", theme: resolvedTheme });
          if (pluginInput) {
            postToSandbox({ type: "lukit:input", value: pluginInput });
          }
        }}
      />
    </div>
  );
};
