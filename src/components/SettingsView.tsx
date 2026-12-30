import React from "react";
import {
  ChevronRight,
  Cloud,
  Cpu,
  FileType,
  Info,
  Keyboard,
  Palette,
  Search,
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
import { AboutSection } from "./settings/AboutAndConfigSections";

export const SettingsView: React.FC<SettingsViewProps> = (props) => {
  const { config, appCount, dataRoot, onUpdateConfig } = props;
  const ctrl = useSettingsController(props);
  const { section, setSection } = ctrl;

  return (
    <div
      className="win-settings-layout"
      data-highlighted-setting={ctrl.highlightedSettingId ?? undefined}
    >
      {/* 左侧定宽 182px Fluent NavigationView（2 组 7 分区） */}
      <aside className="win-settings-sidebar" aria-label="设置导航">
        <div className="win-nav-group">
          <div className="win-nav-group-label">基础设置</div>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "appearance" ? "is-active" : ""}`}
            onClick={() => setSection("appearance")}
          >
            <Palette size={15} />
            <span>常规与外观</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>检索与索引</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "shortcuts" ? "is-active" : ""}`}
            onClick={() => setSection("shortcuts")}
          >
            <Keyboard size={15} />
            <span>快捷键</span>
          </button>
        </div>

        <div className="win-nav-group">
          <div className="win-nav-group-label">能力与数据</div>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "sync" ? "is-active" : ""}`}
            onClick={() => setSection("sync")}
          >
            <Cloud size={15} />
            <span>云同步与安全</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "runtimes" ? "is-active" : ""}`}
            onClick={() => setSection("runtimes")}
          >
            <Cpu size={15} />
            <span>本地运行时</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "fileAssociations" ? "is-active" : ""}`}
            onClick={() => setSection("fileAssociations")}
          >
            <FileType size={15} />
            <span>文件关联</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${!ctrl.isSearching && section === "about" ? "is-active" : ""}`}
            onClick={() => setSection("about")}
          >
            <Info size={15} />
            <span>关于与数据</span>
          </button>
        </div>
      </aside>

      {/* 右侧 Fluent 2 内容区（支持实时全局设置检索与直达高亮） */}
      <section className="win-settings-content">
        {ctrl.isSearching ? (
          <div className="win-search-results">
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">搜索设置</h2>
                <p className="win-pane-subtitle">
                  关键词「{ctrl.trimmedQuery}」共匹配 {ctrl.searchResults.length} 项设置，点击直达对应位置
                </p>
              </div>
            </header>

            {ctrl.searchResults.length === 0 ? (
              <div className="win-empty-box">
                <Search size={18} className="win-muted-icon" />
                <span>未找到与「{ctrl.trimmedQuery}」匹配的设置项</span>
              </div>
            ) : (
              <div className="win-group-surface">
                {ctrl.searchResults.map((entry) => (
                  <button
                    key={entry.id}
                    type="button"
                    className="win-search-hit"
                    onClick={() => ctrl.jumpToSearchEntry(entry)}
                  >
                    <div className="win-search-hit-body">
                      <div className="win-search-hit-title">
                        <span>{entry.title}</span>
                        <span className="win-tag-pill">{entry.sectionLabel}</span>
                      </div>
                      <div className="win-search-hit-desc">{entry.description}</div>
                    </div>
                    <ChevronRight size={14} className="win-muted-icon" />
                  </button>
                ))}
              </div>
            )}
          </div>
        ) : (
          <>
            {section === "appearance" && (
              <AppearanceSection
                config={config}
                autostartEnabled={ctrl.autostartEnabled}
                togglingAutostart={ctrl.togglingAutostart}
                feedback={ctrl.appearanceFeedback}
                onDismissFeedback={() => ctrl.setAppearanceFeedback(null)}
                handleThemeChange={ctrl.handleThemeChange}
                handleMaterialChange={ctrl.handleMaterialChange}
                handleHideOnBlurChange={ctrl.handleHideOnBlurChange}
                handleViewRetentionChange={ctrl.handleViewRetentionChange}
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
                feedback={ctrl.behaviorFeedback}
                onDismissFeedback={() => ctrl.setBehaviorFeedback(null)}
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
                handleFrecencyChange={ctrl.handleFrecencyChange}
                handleAppsFirstChange={ctrl.handleAppsFirstChange}
                handleClipboardAutoFillChange={ctrl.handleClipboardAutoFillChange}
                handleRegexMatchChange={ctrl.handleRegexMatchChange}
                handleRescan={ctrl.handleRescan}
                handlePickLocalApp={ctrl.handlePickLocalApp}
                handleDeleteCustomApp={ctrl.handleDeleteCustomApp}
                handleSaveRegexRule={ctrl.handleSaveRegexRule}
                handleToggleRegexRule={ctrl.handleToggleRegexRule}
                handleDeleteRegexRule={ctrl.handleDeleteRegexRule}
              />
            )}

            {section === "shortcuts" && (
              <ShortcutsSection
                config={config}
                recordingHotkey={ctrl.recordingHotkey}
                setRecordingHotkey={ctrl.setRecordingHotkey}
                hotkeySaved={ctrl.hotkeySaved}
                feedback={ctrl.shortcutFeedback}
                onDismissFeedback={() => ctrl.setShortcutFeedback(null)}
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
                davFolder={ctrl.davFolder}
                setDavFolder={ctrl.setDavFolder}
                davRemotePath={ctrl.davRemotePath}
                setDavRemotePath={ctrl.setDavRemotePath}
                maxPluginSyncKb={ctrl.maxPluginSyncKb}
                handleMaxPluginSyncKbChange={ctrl.handleMaxPluginSyncKbChange}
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
                feedback={ctrl.syncFeedback}
                onDismissFeedback={() => ctrl.setSyncFeedback(null)}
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
                handleTestSyncConnection={ctrl.handleTestSyncConnection}
                handleSyncOrSave={ctrl.handleSyncOrSave}
                handleConfirmPushSync={ctrl.handleConfirmPushSync}
                handleConfirmPullSync={ctrl.handleConfirmPullSync}
                handleSaveMasterKey={ctrl.handleSaveMasterKey}
                handleConfirmClearKey={ctrl.handleConfirmClearKey}
              />
            )}

            {section === "runtimes" && (
              <RuntimesSection
                config={config}
                appInfo={ctrl.appInfo}
                onUpdateConfig={onUpdateConfig}
              />
            )}

            {section === "fileAssociations" && <FileAssociationsSection />}

            {section === "about" && (
              <AboutSection
                appInfo={ctrl.appInfo}
                dataRoot={dataRoot}
                configJsonText={ctrl.configJsonText}
                copied={ctrl.copied}
                checkingUpdate={ctrl.checkingUpdate}
                updateResult={ctrl.updateResult}
                feedback={ctrl.aboutFeedback}
                onDismissFeedback={() => ctrl.setAboutFeedback(null)}
                envCopied={ctrl.envCopied}
                handleOpenDataDir={ctrl.handleOpenDataDir}
                handleCopyConfig={ctrl.handleCopyConfig}
                handleOpenExternalUrl={ctrl.handleOpenExternalUrl}
                handleCheckUpdate={ctrl.handleCheckUpdate}
                handleCopyEnvInfo={ctrl.handleCopyEnvInfo}
              />
            )}
          </>
        )}
      </section>
    </div>
  );
};
