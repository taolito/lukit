use std::fs;
use std::path::PathBuf;

use crate::error::{LukitError, LukitResult};

/// 管理 ~/.lukit/ 本地优先数据目录（类 Obsidian .obsidian 结构）
#[derive(Debug, Clone)]
pub struct LukitPaths {
    pub root: PathBuf,
    pub cache_dir: PathBuf,
    pub icons_dir: PathBuf,
    pub plugins_dir: PathBuf,
}

impl LukitPaths {
    pub fn resolve() -> LukitResult<Self> {
        let home = dirs::home_dir().ok_or(LukitError::HomeDirNotFound)?;
        Ok(Self::from_root(home.join(".lukit")))
    }

    pub fn from_root(root: PathBuf) -> Self {
        let cache_dir = root.join(".cache");
        let icons_dir = cache_dir.join("icons");
        let plugins_dir = root.join("plugins");
        Self {
            root,
            cache_dir,
            icons_dir,
            plugins_dir,
        }
    }

    pub fn ensure_dirs(&self) -> LukitResult<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.cache_dir)?;
        fs::create_dir_all(&self.icons_dir)?;
        fs::create_dir_all(&self.plugins_dir)?;
        fs::create_dir_all(self.clipboard_history_images_dir())?;
        Ok(())
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    pub fn community_plugins_path(&self) -> PathBuf {
        self.root.join("community-plugins.json")
    }

    /// 本地专用的统一同步加密主密钥文件（永不上传到 WebDAV）
    pub fn sync_key_path(&self) -> PathBuf {
        self.root.join("sync-key.json")
    }

    /// 上次同步完成时的基准快照（用于字段级三方合并，仅存本地）
    pub fn sync_base_path(&self) -> PathBuf {
        self.root.join("sync-base.json")
    }

    /// 宿主隔离加密托管的插件凭证库（仅存本地，永不上传 WebDAV）
    pub fn secrets_vault_path(&self) -> PathBuf {
        self.root.join("secrets.vault.json")
    }

    /// 插件受控 Sidecar 原生可执行文件目录
    pub fn plugin_bin_dir(&self, plugin_id: &str) -> PathBuf {
        self.plugin_dir(plugin_id).join("bin")
    }

    pub fn plugin_dir(&self, plugin_id: &str) -> PathBuf {
        self.plugins_dir.join(plugin_id)
    }

    /// 插件独立运行期数据目录（~/.lukit/plugin-data/<plugin_id>/），与插件代码目录物理隔离，
    /// 供 Sidecar 状态、日志、缓存、数据库自由读写，永不触发热重载误杀且跨升级保留数据。
    pub fn plugin_data_dir(&self, plugin_id: &str) -> PathBuf {
        self.root.join("plugin-data").join(plugin_id)
    }

    /// 插件私有二进制附件目录（不参与 WebDAV 同步）
    pub fn plugin_blobs_dir(&self, plugin_id: &str) -> PathBuf {
        self.plugin_dir(plugin_id).join("blobs")
    }

    /// 插件可同步配置数据文件（与仅本地的 data.json 隔离）
    pub fn plugin_sync_data_path(&self, plugin_id: &str) -> PathBuf {
        self.plugin_dir(plugin_id).join("sync-data.json")
    }

    /// 宿主级剪贴板历史目录（永不上传到 WebDAV）
    pub fn clipboard_history_dir(&self) -> PathBuf {
        self.root.join("clipboard-history")
    }

    pub fn clipboard_history_index_path(&self) -> PathBuf {
        self.clipboard_history_dir().join("index.json")
    }

    pub fn clipboard_history_images_dir(&self) -> PathBuf {
        self.clipboard_history_dir().join("images")
    }

    pub fn app_index_cache_path(&self) -> PathBuf {
        self.cache_dir.join("app-index.bin")
    }

    /// 宿主级按需下载的运行时与模型目录（~/.lukit/runtimes/，永不上传到 WebDAV）
    pub fn runtimes_dir(&self) -> PathBuf {
        self.root.join("runtimes")
    }

    pub fn runtime_category_dir(&self, category: &str) -> PathBuf {
        self.runtimes_dir().join(category)
    }

    pub fn runtime_package_dir(&self, category: &str, package_id: &str, version: &str) -> PathBuf {
        self.runtime_category_dir(category)
            .join(package_id)
            .join(version)
    }

    pub fn runtime_manifest_cache_path(&self) -> PathBuf {
        self.cache_dir.join("runtimes-manifest.json")
    }

    /// OCR Sidecar 临时像素帧交换目录（每次识别后立即删除）
    pub fn ocr_ipc_dir(&self) -> PathBuf {
        self.cache_dir.join("ocr-ipc")
    }
}
