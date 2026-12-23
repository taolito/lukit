import React from "react";
import {
  EyeOff,
  Layers,
  Power,
  RefreshCw,
} from "lucide-react";
import type { LukitConfig, MaterialMode, ThemeMode } from "../../types/config";
import {
  SegmentedControl,
  SettingsCard,
  ThemeThumbCard,
  WinToggleSwitch,
} from "./FluentControls";

export interface AppearanceSectionProps {
  config: LukitConfig;
  autostartEnabled: boolean;
  togglingAutostart: boolean;
  handleThemeChange: (theme: ThemeMode) => void;
  handleMaterialChange: (material: MaterialMode) => void;
  handleHideOnBlurChange: (hideOnBlur: boolean) => void;
  handleAutoUpdatePluginsChange: (autoUpdatePlugins: boolean) => void;
  handleToggleAutostart: (next: boolean) => Promise<void>;
}

export const AppearanceSection: React.FC<AppearanceSectionProps> = ({
  config,
  autostartEnabled,
  togglingAutostart,
  handleThemeChange,
  handleMaterialChange,
  handleHideOnBlurChange,
  handleAutoUpdatePluginsChange,
  handleToggleAutostart,
}) => {
  return (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">常规与外观</h2>
                <p className="win-pane-subtitle">
                  调整启动方式、主题色彩与窗口材质
                </p>
              </div>
            </header>

            <SettingsCard
              icon={<Power size={16} />}
              title="开机自动启动"
              description="登录系统后在后台静默启动"
              action={
                <WinToggleSwitch
                  checked={autostartEnabled}
                  disabled={togglingAutostart}
                  onChange={handleToggleAutostart}
                  ariaLabel="开机自动启动"
                />
              }
            />

            <div className="win-section-block">
              <div className="win-block-label">色彩模式</div>
              <div className="win-theme-grid">
                <ThemeThumbCard
                  mode="dark"
                  label="深色柔雾"
                  active={config.theme === "dark"}
                  onSelect={handleThemeChange}
                />
                <ThemeThumbCard
                  mode="light"
                  label="浅色冰霜"
                  active={config.theme === "light"}
                  onSelect={handleThemeChange}
                />
                <ThemeThumbCard
                  mode="system"
                  label="跟随系统"
                  active={config.theme === "system"}
                  onSelect={handleThemeChange}
                />
              </div>
            </div>

            <SettingsCard
              icon={<Layers size={16} />}
              title="窗口表面材质"
              description="云母柔雾通透，亚克力半透明磨砂"
              action={
                <SegmentedControl<MaterialMode>
                  value={config.material || "mica"}
                  onChange={handleMaterialChange}
                  options={[
                    { value: "mica", label: "Mica 柔雾" },
                    { value: "acrylic", label: "Acrylic" },
                  ]}
                />
              }
            />

            <SettingsCard
              icon={<EyeOff size={16} />}
              title="失焦时自动隐藏窗口"
              description="切换到其他窗口时自动隐藏"
              action={
                <WinToggleSwitch
                  checked={config.window.hideOnBlur}
                  onChange={handleHideOnBlurChange}
                  ariaLabel="失焦时自动隐藏窗口"
                />
              }
            />

            <SettingsCard
              icon={<RefreshCw size={16} />}
              title="插件自动更新"
              description="有新版本时在后台自动更新已安装插件"
              action={
                <WinToggleSwitch
                  checked={config.autoUpdatePlugins ?? true}
                  onChange={handleAutoUpdatePluginsChange}
                  ariaLabel="插件自动更新"
                />
              }
            />
          </>
  );
};
