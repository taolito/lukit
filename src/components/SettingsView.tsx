import React from "react";
import {
  Cloud,
  Cpu,
  FileCode2,
  FileType,
  Info,
  Keyboard,
  Palette,
  SlidersHorizontal,
} from "lucide-react";
import { useSettingsController } from "../hooks/useSettingsController";
import type { SettingsViewProps } from "./settings/constants";
import { AppearanceSection } from "./settings/AppearanceSection";
import { BehaviorSection } from "./settings/BehaviorSection";
import { RuntimesSection } from "./settings/RuntimesSection";
import { SyncSection } from "./settings/SyncSection";
import { ShortcutsSection } from "./settings/ShortcutsSection";
import { FileAssociationsSection } from "./settings/FileAssociationsSection";
import { AboutSection, ConfigSection } from "./settings/AboutAndConfigSections";

export const SettingsView: React.FC<SettingsViewProps> = (props) => {
  const { config, appCount, dataRoot, onUpdateConfig } = props;
  const ctrl = useSettingsController(props);
  const { section, setSection } = ctrl;

  return (
    <div className="win-settings-layout">
      {/* 左侧 3 列 Fluent NavigationView */}
      <aside className="win-settings-sidebar" aria-label="设置导航">
        <div className="win-nav-group">
          <button
            type="button"
            className={`win-nav-item ${section === "appearance" ? "is-active" : ""}`}
            onClick={() => setSection("appearance")}
          >
            <Palette size={15} />
            <span>常规与外观</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>检索与索引</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "runtimes" ? "is-active" : ""}`}
            onClick={() => setSection("runtimes")}
          >
            <Cpu size={15} />
            <span>本地运行时</span>
          </button>
        </div>

        <div className="win-nav-group">
          <div className="win-nav-group-label">系统与数据</div>
          <button
            type="button"
            className={`win-nav-item ${section === "sync" ? "is-active" : ""}`}
            onClick={() => setSection("sync")}
          >
            <Cloud size={15} />
            <span>云同步与加密</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "config" ? "is-active" : ""}`}
            onClick={() => setSection("config")}
          >
            <FileCode2 size={15} />
            <span>本地配置</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "fileAssociations" ? "is-active" : ""}`}
            onClick={() => setSection("fileAssociations")}
          >
            <FileType size={15} />
            <span>文件关联</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "shortcuts" ? "is-active" : ""}`}
            onClick={() => setSection("shortcuts")}
          >
            <Keyboard size={15} />
            <span>快捷键</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "about" ? "is-active" : ""}`}
            onClick={() => setSection("about")}
          >
            <Info size={15} />
            <span>关于</span>
          </button>
        </div>
      </aside>

      {/* 右侧 9 列 WinUI 3 内容区 */}
      <section className="win-settings-content">
        {section === "appearance" && (
          <AppearanceSection
            config={config}
            autostartEnabled={ctrl.autostartEnabled}
            togglingAutostart={ctrl.togglingAutostart}
            handleThemeChange={ctrl.handleThemeChange}
            handleMaterialChange={ctrl.handleMaterialChange}
            handleHideOnBlurChange={ctrl.handleHideOnBlurChange}
            handleAutoUpdatePluginsChange={ctrl.handleAutoUpdatePluginsChange}
            handleToggleAutostart={ctrl.handleToggleAutostart}
          />
        )}

        {section === "behavior" && (
          <BehaviorSection
            config={config}
            appCount={appCount}
            rescanning={ctrl.rescanning}
            rescanDone={ctrl.rescanDone}
            pickingAppFile={ctrl.pickingAppFile}
            showAddRegexForm={ctrl.showAddRegexForm}
            setShowAddRegexForm={ctrl.setShowAddRegexForm}
            regexTargetId={ctrl.regexTargetId}
            setRegexTargetId={ctrl.setRegexTargetId}
            regexPattern={ctrl.regexPattern}
            setRegexPattern={ctrl.setRegexPattern}
            regexNote={ctrl.regexNote}
            setRegexNote={ctrl.setRegexNote}
            regexSample={ctrl.regexSample}
            setRegexSample={ctrl.setRegexSample}
            regexValidation={ctrl.regexValidation}
            targetOptions={ctrl.targetOptions}
            handlePinyinChange={ctrl.handlePinyinChange}
            handleRegexMatchChange={ctrl.handleRegexMatchChange}
            handleRescan={ctrl.handleRescan}
            handlePickLocalApp={ctrl.handlePickLocalApp}
            handleDeleteCustomApp={ctrl.handleDeleteCustomApp}
            handleSaveRegexRule={ctrl.handleSaveRegexRule}
            handleToggleRegexRule={ctrl.handleToggleRegexRule}
            handleDeleteRegexRule={ctrl.handleDeleteRegexRule}
          />
        )}

        {section === "fileAssociations" && <FileAssociationsSection />}

        {section === "runtimes" && (
          <RuntimesSection
            config={config}
            appInfo={ctrl.appInfo}
            onUpdateConfig={onUpdateConfig}
          />
        )}

        {section === "sync" && (
          <SyncSection
            config={config}
            activeProtocol={ctrl.activeProtocol}
            syncEnabled={ctrl.syncEnabled}
            activeMeta={ctrl.activeMeta}
            autoSyncEnabled={ctrl.autoSyncEnabled}
            autoSyncInterval={ctrl.autoSyncInterval}
            autoSyncIntervalText={ctrl.autoSyncIntervalText}
            davUrl={ctrl.davUrl}
            setDavUrl={ctrl.setDavUrl}
            davUser={ctrl.davUser}
            setDavUser={ctrl.setDavUser}
            davPass={ctrl.davPass}
            setDavPass={ctrl.setDavPass}
            gitRepoUrl={ctrl.gitRepoUrl}
            setGitRepoUrl={ctrl.setGitRepoUrl}
            gitBranch={ctrl.gitBranch}
            setGitBranch={ctrl.setGitBranch}
            gitToken={ctrl.gitToken}
            setGitToken={ctrl.setGitToken}
            s3Endpoint={ctrl.s3Endpoint}
            setS3Endpoint={ctrl.setS3Endpoint}
            s3Bucket={ctrl.s3Bucket}
            setS3Bucket={ctrl.setS3Bucket}
            s3Region={ctrl.s3Region}
            setS3Region={ctrl.setS3Region}
            s3AccessKey={ctrl.s3AccessKey}
            setS3AccessKey={ctrl.setS3AccessKey}
            s3SecretKey={ctrl.s3SecretKey}
            setS3SecretKey={ctrl.setS3SecretKey}
            syncBusy={ctrl.syncBusy}
            syncDone={ctrl.syncDone}
            showAdvancedSync={ctrl.showAdvancedSync}
            setShowAdvancedSync={ctrl.setShowAdvancedSync}
            confirmPullSync={ctrl.confirmPullSync}
            setConfirmPullSync={ctrl.setConfirmPullSync}
            confirmPushSync={ctrl.confirmPushSync}
            setConfirmPushSync={ctrl.setConfirmPushSync}
            confirmClearKey={ctrl.confirmClearKey}
            setConfirmClearKey={ctrl.setConfirmClearKey}
            encStatus={ctrl.encStatus}
            masterKeyInput={ctrl.masterKeyInput}
            setMasterKeyInput={ctrl.setMasterKeyInput}
            keySaved={ctrl.keySaved}
            handleToggleSyncEnabled={ctrl.handleToggleSyncEnabled}
            handleProtocolChange={ctrl.handleProtocolChange}
            handleToggleAutoSync={ctrl.handleToggleAutoSync}
            handleAutoSyncIntervalChange={ctrl.handleAutoSyncIntervalChange}
            handleSyncOrSave={ctrl.handleSyncOrSave}
            handleConfirmPushSync={ctrl.handleConfirmPushSync}
            handleConfirmPullSync={ctrl.handleConfirmPullSync}
            handleSaveMasterKey={ctrl.handleSaveMasterKey}
            handleConfirmClearKey={ctrl.handleConfirmClearKey}
          />
        )}

        {section === "config" && (
          <ConfigSection
            copied={ctrl.copied}
            dataRoot={dataRoot}
            configJsonText={ctrl.configJsonText}
            handleOpenDataDir={ctrl.handleOpenDataDir}
            handleCopyConfig={ctrl.handleCopyConfig}
          />
        )}

        {section === "shortcuts" && (
          <ShortcutsSection
            config={config}
            recordingHotkey={ctrl.recordingHotkey}
            setRecordingHotkey={ctrl.setRecordingHotkey}
            hotkeySaved={ctrl.hotkeySaved}
            installedPlugins={ctrl.installedPlugins}
            recordingPluginTarget={ctrl.recordingPluginTarget}
            setRecordingPluginTarget={ctrl.setRecordingPluginTarget}
            newShortcutPluginId={ctrl.newShortcutPluginId}
            setNewShortcutPluginId={ctrl.setNewShortcutPluginId}
            newShortcutFeature={ctrl.newShortcutFeature}
            setNewShortcutFeature={ctrl.setNewShortcutFeature}
            showAddPluginShortcut={ctrl.showAddPluginShortcut}
            setShowAddPluginShortcut={ctrl.setShowAddPluginShortcut}
            confirmUnbindTargetKey={ctrl.confirmUnbindTargetKey}
            setConfirmUnbindTargetKey={ctrl.setConfirmUnbindTargetKey}
            shortcutKeys={ctrl.shortcutKeys}
            boundPluginShortcuts={ctrl.boundPluginShortcuts}
            pluginById={ctrl.pluginById}
            selectedAddPlugin={ctrl.selectedAddPlugin}
            handleUnbindPluginShortcut={ctrl.handleUnbindPluginShortcut}
            handleResetHotkey={ctrl.handleResetHotkey}
          />
        )}

        {section === "about" && (
          <AboutSection
            appInfo={ctrl.appInfo}
            dataRoot={dataRoot}
            checkingUpdate={ctrl.checkingUpdate}
            updateResult={ctrl.updateResult}
            envCopied={ctrl.envCopied}
            handleOpenDataDir={ctrl.handleOpenDataDir}
            handleOpenExternalUrl={ctrl.handleOpenExternalUrl}
            handleCheckUpdate={ctrl.handleCheckUpdate}
            handleCopyEnvInfo={ctrl.handleCopyEnvInfo}
          />
        )}
      </section>
    </div>
  );
};
