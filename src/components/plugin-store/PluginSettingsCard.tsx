import React from "react";
import type { PluginSettingsPayload } from "../../types/store";

export interface PluginSettingsCardProps {
  pluginSettings: PluginSettingsPayload;
  settingsDraft: Record<string, unknown>;
  setSettingsDraft: React.Dispatch<React.SetStateAction<Record<string, unknown>>>;
  savingSettings: boolean;
  settingsSaved?: boolean;
  handleSavePluginSettings: (e: React.FormEvent) => Promise<void>;
}

export const PluginSettingsCard: React.FC<PluginSettingsCardProps> = ({
  pluginSettings,
  settingsDraft,
  setSettingsDraft,
  savingSettings,
  settingsSaved = false,
  handleSavePluginSettings,
}) => {
  return (
    <form
      className="fluent-card store-settings-card"
      onSubmit={handleSavePluginSettings}
    >
      <div className="store-pane-header">
        <div className="store-detail-card-title">插件配置</div>
        <button
          type="submit"
          className="fluent-btn primary"
          disabled={savingSettings}
        >
          {savingSettings ? "保存中..." : settingsSaved ? "已保存 ✓" : "保存配置"}
        </button>
      </div>
      <div className="store-settings-list">
        {pluginSettings.schema.map((field) => {
          const masked = pluginSettings.secretPreviews?.[field.key];
          const curVal = settingsDraft[field.key];
          return (
            <label key={field.key} className="store-settings-field">
              <div className="store-settings-label-row">
                <span className="store-settings-label">{field.label}</span>
                {field.secret && (
                  <span className="store-pill">
                    {masked ? `已加密托管：${masked}` : "宿主加密托管"}
                  </span>
                )}
                {field.sync && !field.secret && (
                  <span className="store-pill">参与云同步</span>
                )}
              </div>
              {field.description && (
                <span className="store-perm-desc">{field.description}</span>
              )}
              {field.type === "boolean" ? (
                <input
                  type="checkbox"
                  checked={Boolean(curVal)}
                  onChange={(e) =>
                    setSettingsDraft((prev) => ({
                      ...prev,
                      [field.key]: e.target.checked,
                    }))
                  }
                />
              ) : field.type === "select" && field.options?.length ? (
                <select
                  className="fluent-input"
                  value={String(curVal ?? "")}
                  onChange={(e) =>
                    setSettingsDraft((prev) => ({
                      ...prev,
                      [field.key]: e.target.value,
                    }))
                  }
                >
                  {field.options.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  type={
                    field.secret || field.type === "password"
                      ? "password"
                      : field.type === "number"
                      ? "number"
                      : "text"
                  }
                  className="fluent-input"
                  placeholder={
                    field.secret && masked
                      ? "留空保持不变，输入新值覆盖"
                      : field.placeholder || ""
                  }
                  value={
                    curVal === undefined || curVal === null
                      ? ""
                      : String(curVal)
                  }
                  onChange={(e) =>
                    setSettingsDraft((prev) => ({
                      ...prev,
                      [field.key]:
                        field.type === "number"
                          ? Number(e.target.value)
                          : e.target.value,
                    }))
                  }
                />
              )}
            </label>
          );
        })}
      </div>
    </form>
  );
};
