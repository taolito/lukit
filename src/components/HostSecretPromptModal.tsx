import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { KeyRound, ShieldCheck, X } from "lucide-react";

export interface PendingSecretPrompt {
  reqId: number;
  key: string;
  label: string;
  description: string;
  placeholder: string;
}

interface HostSecretPromptModalProps {
  pluginId: string;
  prompt: PendingSecretPrompt;
  onCancel: () => void;
  onSaved: (meta: Record<string, unknown>) => void;
  onNotify: (message: string, ms?: number) => boolean | void;
}

export function HostSecretPromptModal({
  pluginId,
  prompt,
  onCancel,
  onSaved,
  onNotify,
}: HostSecretPromptModalProps) {
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!draft.trim() || saving) return;
    setSaving(true);
    try {
      const meta = await invoke<Record<string, unknown>>(
        "set_plugin_secret_from_host",
        {
          pluginId,
          key: prompt.key,
          label: prompt.label,
          plaintext: draft.trim(),
        }
      );
      onSaved(meta);
      onNotify(`已通过宿主安全加密托管「${prompt.label}」`);
      setDraft("");
    } catch (err) {
      onNotify(`保存凭证失败：${String(err)}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="host-secret-overlay" role="dialog" aria-modal="true">
      <form className="fluent-card host-secret-card" onSubmit={handleSubmit}>
        <div className="host-secret-head">
          <div className="host-secret-title">
            <KeyRound size={15} />
            <span>安全凭证 · {prompt.label}</span>
          </div>
          <button
            type="button"
            className="host-secret-close"
            onClick={onCancel}
            aria-label="取消"
          >
            <X size={14} />
          </button>
        </div>
        <div className="host-secret-desc">{prompt.description}</div>
        <input
          type="password"
          autoFocus
          className="fluent-input"
          placeholder={prompt.placeholder}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
        />
        <div className="host-secret-footer">
          <span className="host-secret-badge">
            <ShieldCheck size={12} />
            <span>仅以 {"{{secret:" + prompt.key + "}}"} 占位符提供给插件</span>
          </span>
          <div className="host-secret-actions">
            <button type="button" className="fluent-btn" onClick={onCancel}>
              取消
            </button>
            <button
              type="submit"
              className="fluent-btn primary"
              disabled={!draft.trim() || saving}
            >
              {saving ? "保存中..." : "加密保存"}
            </button>
          </div>
        </div>
      </form>
    </div>
  );
}
