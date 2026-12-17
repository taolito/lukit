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

    pub fn stores_path(&self) -> PathBuf {
        self.root.join("stores.json")
    }

    pub fn community_plugins_path(&self) -> PathBuf {
        self.root.join("community-plugins.json")
    }

    /// 本地专用的统一同步加密主密钥文件（永不上传到 WebDAV）
    pub fn sync_key_path(&self) -> PathBuf {
        self.root.join("sync-key.json")
    }

    pub fn plugin_dir(&self, plugin_id: &str) -> PathBuf {
        self.plugins_dir.join(plugin_id)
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
}
