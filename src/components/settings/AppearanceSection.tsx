import React from "react";
import {
  Clock,
  EyeOff,
  Layers,
  Power,
  RefreshCw,
} from "lucide-react";
import type { LukitConfig, MaterialMode, ThemeMode } from "../../types/config";
import type { SectionFeedback } from "../../hooks/useSettingsController";
import {
  InlineBanner,
  SegmentedControl,
  SettingsGroup,
  SettingsRow,
  ThemeThumbCard,
  WinToggleSwitch,
} from "./FluentControls";

export interface AppearanceSectionProps {
  config: LukitConfig;
  autostartEnabled: boolean;
  togglingAutostart: boolean;
  feedback: SectionFeedback | null;
  onDismissFeedback: () => void;
  handleThemeChange: (theme: ThemeMode) => void;
  handleMaterialChange: (material: MaterialMode) => void;
  handleHideOnBlurChange: (hideOnBlur: boolean) => void;
  handleViewRetentionChange: (seconds: number) => void;
  handleAutoUpdatePluginsChange: (autoUpdatePlugins: boolean) => void;
  handleToggleAutostart: (next: boolean) => Promise<void>;
}

const RETENTION_OPTIONS = [
  { value: 0, label: "立即" },
  { value: 30, label: "30 秒" },
  { value: 120, label: "2 分钟" },
  { value: 300, label: "5 分钟" },
];

export const AppearanceSection: React.FC<AppearanceSectionProps> = ({
  config,
  autostartEnabled,
  togglingAutostart,
  feedback,
  onDismissFeedback,
  handleThemeChange,
  handleMaterialChange,
  handleHideOnBlurChange,
  handleViewRetentionChange,
  handleAutoUpdatePluginsChange,
  handleToggleAutostart,
}) => {
  const retentionSec = config.window?.viewRetentionSeconds ?? 30;
  const matchedRetention = RETENTION_OPTIONS.some((o) => o.value === retentionSec)
    ? retentionSec
    : 30;

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">常规与外观</h2>
          <p className="win-pane-subtitle">
            配置主题外观、窗口材质、开机启动与用完即走行为
          </p>
        </div>
      </header>

      {feedback && (
        <InlineBanner
          tone={feedback.tone}
          message={feedback.message}
          detail={feedback.detail}
          onDismiss={onDismissFeedback}
        />
      )}

      <SettingsGroup title="外观与材质" settingId="appearance-theme">
        <div className="win-theme-panel">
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
        <SettingsRow
          settingId="appearance-material"
          icon={<Layers size={15} />}
          title="窗口表面材质"
          description="Mica 云母通透低耗，Acrylic 亚克力半透明磨砂"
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
      </SettingsGroup>

      <SettingsGroup title="启动与窗口行为">
        <SettingsRow
          settingId="appearance-autostart"
          icon={<Power size={15} />}
          title="开机自动启动"
          description="登录系统后在后台静默常驻托盘，不弹出主窗口"
          action={
            <WinToggleSwitch
              checked={autostartEnabled}
              disabled={togglingAutostart}
              onChange={handleToggleAutostart}
              ariaLabel="开机自动启动"
            />
          }
        />
        <SettingsRow
          settingId="appearance-blur"
          icon={<EyeOff size={15} />}
          title="失焦时自动隐藏窗口"
          description="点击外部应用或切换窗口时自动收起启动器"
          action={
            <WinToggleSwitch
              checked={config.window.hideOnBlur}
              onChange={handleHideOnBlurChange}
              ariaLabel="失焦时自动隐藏窗口"
            />
          }
        />
        <SettingsRow
          icon={<Clock size={15} />}
          title="隐藏后视图保留时长"
          description="收起主窗后保留当前停靠插件或设置页的时间，超时自动回到主搜索框"
          action={
            <SegmentedControl<number>
              value={matchedRetention}
              onChange={handleViewRetentionChange}
              options={RETENTION_OPTIONS}
            />
          }
        />
      </SettingsGroup>

      <SettingsGroup title="插件更新" settingId="appearance-autoupdate">
        <SettingsRow
          icon={<RefreshCw size={15} />}
          title="后台自动更新插件"
          description="商店发布新版本时静默升级已安装插件，自启动插件升级后自动重启"
          action={
            <WinToggleSwitch
              checked={config.autoUpdatePlugins ?? true}
              onChange={handleAutoUpdatePluginsChange}
              ariaLabel="后台自动更新插件"
            />
          }
        />
      </SettingsGroup>
    </>
  );
};
