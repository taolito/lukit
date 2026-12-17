import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, Monitor, Moon, RefreshCw, Sun } from "lucide-react";
import {
  COLOR_SCHEMES,
  type ColorScheme,
  type LukitConfig,
  type ThemeMode,
} from "../types/config";

interface SettingsViewProps {
  config: LukitConfig;
  appCount: number;
  dataRoot: string;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
  onRescanned: (count: number) => void;
  onBack: () => void;
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  config,
  appCount,
  dataRoot,
  onUpdateConfig,
  onRescanned,
  onBack,
}) => {
  const [scanning, setScanning] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const setScheme = async (colorScheme: ColorScheme) => {
    await onUpdateConfig({ ...config, colorScheme });
  };

  const setMode = async (theme: ThemeMode) => {
    await onUpdateConfig({ ...config, theme });
  };

  const toggleHideOnBlur = async () => {
    await onUpdateConfig({
      ...config,
      window: {
        ...config.window,
        hideOnBlur: !config.window.hideOnBlur,
      },
    });
  };

  const handleRescan = async () => {
    setScanning(true);
    setNotice(null);
    try {
      const count = await invoke<number>("rescan_apps");
      onRescanned(count);
      setNotice(`扫描完成，已索引 ${count} 个本地应用`);
    } catch (err) {
      setNotice(`扫描失败：${String(err)}`);
    } finally {
      setScanning(false);
    }
  };

  return (
    <div className="settings-view">
      <header className="store-header" data-tauri-drag-region>
        <button className="icon-btn" onClick={onBack} title="返回搜索 (Esc)">
          <ArrowLeft size={16} />
          <span>返回</span>
        </button>
        <div className="plugin-host-title">Lukit 偏好设置</div>
        <span className="pill-badge">Material Design 3</span>
      </header>

      {notice && <div className="store-notice">{notice}</div>}

      <div className="settings-body">
        <section className="settings-section">
          <div className="settings-section-title">MD3 配色方案</div>
          <div className="scheme-grid">
            {COLOR_SCHEMES.map((s) => (
              <button
                key={s.id}
                className={`scheme-card ${
                  config.colorScheme === s.id ? "is-selected" : ""
                }`}
                onClick={() => setScheme(s.id)}
                title={s.desc}
              >
                <span
                  className="scheme-swatch"
                  style={{
                    background: `linear-gradient(135deg, ${s.swatchLight} 50%, ${s.containerPreview} 50%)`,
                  }}
                />
                <span className="scheme-name">{s.name}</span>
              </button>
            ))}
          </div>
        </section>

        <section className="settings-section">
          <div className="settings-section-title">外观模式与窗口行为</div>
          <div className="settings-row">
            <div>
              <div className="settings-label">明暗模式</div>
              <div className="settings-desc">切换浅色、深色或跟随系统外观</div>
            </div>
            <div className="store-tabs">
              <button
                className={`store-tab ${config.theme === "system" ? "is-active" : ""}`}
                onClick={() => setMode("system")}
              >
                <Monitor size={13} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                系统
              </button>
              <button
                className={`store-tab ${config.theme === "light" ? "is-active" : ""}`}
                onClick={() => setMode("light")}
              >
                <Sun size={13} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                浅色
              </button>
              <button
                className={`store-tab ${config.theme === "dark" ? "is-active" : ""}`}
                onClick={() => setMode("dark")}
              >
                <Moon size={13} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                深色
              </button>
            </div>
          </div>

          <div className="settings-row">
            <div>
              <div className="settings-label">失焦自动隐藏窗口</div>
              <div className="settings-desc">点击桌面其他区域时自动隐藏 Lukit</div>
            </div>
            <button
              className={`action-btn ${config.window.hideOnBlur ? "primary" : ""}`}
              onClick={toggleHideOnBlur}
            >
              {config.window.hideOnBlur ? "已开启" : "已关闭"}
            </button>
          </div>
        </section>

        <section className="settings-section">
          <div className="settings-section-title">本地数据与索引</div>
          <div className="settings-row">
            <div>
              <div className="settings-label">已索引本地应用：{appCount} 个</div>
              <div className="settings-desc">
                配置与插件目录：{dataRoot || "~/.lukit"}
              </div>
            </div>
            <button
              className="action-btn primary"
              onClick={handleRescan}
              disabled={scanning}
            >
              <RefreshCw size={14} className={scanning ? "spin" : ""} />
              <span>{scanning ? "扫描中..." : "重新扫描"}</span>
            </button>
          </div>
        </section>
      </div>
    </div>
  );
};
