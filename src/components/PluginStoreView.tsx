import React from "react";
import { ChevronLeft, ChevronRight, Compass, Package, X } from "lucide-react";
import { usePluginStore } from "../hooks/usePluginStore";
import {
  renderCategoryIcon,
  type PluginStoreViewProps,
} from "./plugin-store/helpers";
import { PluginDetailView } from "./plugin-store/PluginDetailView";
import { PluginListView } from "./plugin-store/PluginListView";

export const PluginStoreView: React.FC<PluginStoreViewProps> = ({
  filterQuery,
  active = true,
  onOpenPlugin,
  onOpenPluginSettings,
  onConfigUpdated,
}) => {
  const {
    activeNav,
    sortMode,
    setSortMode,
    setSelectedPluginId,
    confirmUninstallId,
    setConfirmUninstallId,
    confirmDisableId,
    setConfirmDisableId,
    importingLocal,
    actionError,
    setActionError,
    setCarouselIndex,
    lightboxIndex,
    setLightboxIndex,
    setFailedScreenshots,
    catalog,
    installed,
    loading,
    installingIds,
    updatingAll,
    updateAllProgress,
    loadingDetail,
    togglingId,
    uninstallingId,
    settingsSaved,
    shortcutSavedPageId,
    pluginSettings,
    settingsDraft,
    setSettingsDraft,
    savingSettings,
    recordingShortcutTarget,
    setRecordingShortcutTarget,
    savingShortcut,
    categories,
    keyword,
    visibleList,
    featuredPlugins,
    selectedPlugin,
    effectiveDetailDescription,
    effectiveHighlights,
    effectiveFeatures,
    validScreenshotPairs,
    validScreenshots,
    activeCarouselIndex,
    updatablePlugins,
    loadAll,
    handleSelectNav,
    handleSavePluginSettings,
    handleBindPluginShortcut,
    handleInstall,
    handleUpdateAll,
    formatInstallLabel,
    handleImportLocalPackage,
    handleToggleEnabled,
    handleConfirmUninstall,
    resolvePluginIcon,
  } = usePluginStore({ filterQuery, onConfigUpdated });

  return (
    <div className="store-nav-layout">
      {/* 左侧 156px 分类导航栏 */}
      <aside className="store-sidebar" aria-label="插件商店导航">
        <div className="nav-group">
          <div className="nav-group-label">发现</div>
          <button
            type="button"
            className={`nav-item ${activeNav === "all" && !selectedPlugin ? "is-active" : activeNav === "all" ? "is-active" : ""}`}
            onClick={() => handleSelectNav("all")}
          >
            <Compass size={15} />
            <span>全部发现</span>
          </button>
          {categories.map((cat) => (
            <button
              key={cat.id}
              type="button"
              className={`nav-item ${activeNav === cat.id ? "is-active" : ""}`}
              onClick={() => handleSelectNav(cat.id)}
            >
              {renderCategoryIcon(cat.id)}
              <span>{cat.label}</span>
            </button>
          ))}
        </div>

        <div className="store-sidebar-divider" />

        <div className="nav-group">
          <div className="nav-group-label">管理</div>
          <button
            type="button"
            className={`nav-item ${activeNav === "installed" ? "is-active" : ""}`}
            onClick={() => handleSelectNav("installed")}
          >
            <Package size={15} />
            <span className="nav-item-grow">已安装</span>
            <span className="nav-count-badge">{installed.length}</span>
          </button>
        </div>
      </aside>

      {/* 右侧主内容区 */}
      <section className="store-main">
        {actionError && (
          <div
            role="alert"
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              margin: "0 0 12px 0",
              padding: "8px 12px",
              borderRadius: 8,
              background: "rgba(196, 43, 28, 0.12)",
              border: "1px solid rgba(196, 43, 28, 0.28)",
              color: "#c42b1c",
              fontSize: 12,
              lineHeight: 1.4,
            }}
          >
            <span>{actionError}</span>
            <button
              type="button"
              onClick={() => setActionError(null)}
              style={{
                border: "none",
                background: "transparent",
                color: "inherit",
                cursor: "pointer",
                fontWeight: 600,
                padding: "2px 6px",
              }}
              aria-label="关闭提示"
            >
              ×
            </button>
          </div>
        )}

        {/* 1. 插件详情页 */}
        {selectedPlugin ? (
          <PluginDetailView
            selectedPlugin={selectedPlugin}
            loadingDetail={loadingDetail}
            installingIds={installingIds}
            togglingId={togglingId}
            uninstallingId={uninstallingId}
            confirmUninstallId={confirmUninstallId}
            setConfirmUninstallId={setConfirmUninstallId}
            confirmDisableId={confirmDisableId}
            setConfirmDisableId={setConfirmDisableId}
            setSelectedPluginId={setSelectedPluginId}
            setCarouselIndex={setCarouselIndex}
            setLightboxIndex={setLightboxIndex}
            setFailedScreenshots={setFailedScreenshots}
            pluginSettings={pluginSettings}
            settingsDraft={settingsDraft}
            setSettingsDraft={setSettingsDraft}
            savingSettings={savingSettings}
            settingsSaved={settingsSaved}
            shortcutSavedPageId={shortcutSavedPageId}
            recordingShortcutTarget={recordingShortcutTarget}
            setRecordingShortcutTarget={setRecordingShortcutTarget}
            savingShortcut={savingShortcut}
            effectiveDetailDescription={effectiveDetailDescription}
            effectiveHighlights={effectiveHighlights}
            effectiveFeatures={effectiveFeatures}
            validScreenshotPairs={validScreenshotPairs}
            validScreenshots={validScreenshots}
            activeCarouselIndex={activeCarouselIndex}
            onOpenPlugin={onOpenPlugin}
            onOpenPluginSettings={onOpenPluginSettings}
            handleSavePluginSettings={handleSavePluginSettings}
            handleBindPluginShortcut={handleBindPluginShortcut}
            handleInstall={handleInstall}
            formatInstallLabel={formatInstallLabel}
            handleToggleEnabled={handleToggleEnabled}
            handleConfirmUninstall={handleConfirmUninstall}
            resolvePluginIcon={resolvePluginIcon}
          />
        ) : (
          <PluginListView
            active={active}
            activeNav={activeNav}
            sortMode={sortMode}
            setSortMode={setSortMode}
            keyword={keyword}
            catalog={catalog}
            loading={loading}
            importingLocal={importingLocal}
            installingIds={installingIds}
            updatableCount={updatablePlugins.length}
            updatingAll={updatingAll}
            updateAllProgress={updateAllProgress}
            visibleList={visibleList}
            featuredPlugins={featuredPlugins}
            setSelectedPluginId={setSelectedPluginId}
            setConfirmUninstallId={setConfirmUninstallId}
            loadAll={loadAll}
            handleInstall={handleInstall}
            handleUpdateAll={handleUpdateAll}
            formatInstallLabel={formatInstallLabel}
            handleImportLocalPackage={handleImportLocalPackage}
            resolvePluginIcon={resolvePluginIcon}
          />
        )}
      </section>

      {lightboxIndex !== null && validScreenshots[lightboxIndex] && (
        <div
          className="store-lightbox-overlay"
          role="dialog"
          aria-modal="true"
          onClick={() => setLightboxIndex(null)}
        >
          <div
            className="store-lightbox-content"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="store-lightbox-topbar">
              <span className="store-lightbox-counter">
                {selectedPlugin?.name} · {lightboxIndex + 1} /{" "}
                {validScreenshots.length}
              </span>
              <button
                type="button"
                className="store-lightbox-close"
                onClick={() => setLightboxIndex(null)}
                aria-label="关闭预览"
              >
                <X size={15} />
              </button>
            </div>
            <div className="store-lightbox-stage">
              {validScreenshots.length > 1 && (
                <button
                  type="button"
                  className="store-lightbox-nav is-prev"
                  onClick={() =>
                    setLightboxIndex(
                      (lightboxIndex - 1 + validScreenshots.length) %
                        validScreenshots.length
                    )
                  }
                  aria-label="上一张"
                >
                  <ChevronLeft size={18} />
                </button>
              )}
              <img
                src={validScreenshots[lightboxIndex]}
                alt={`${selectedPlugin?.name ?? "插件"} 预览图 ${lightboxIndex + 1}`}
                className="store-lightbox-img"
              />
              {validScreenshots.length > 1 && (
                <button
                  type="button"
                  className="store-lightbox-nav is-next"
                  onClick={() =>
                    setLightboxIndex((lightboxIndex + 1) % validScreenshots.length)
                  }
                  aria-label="下一张"
                >
                  <ChevronRight size={18} />
                </button>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
