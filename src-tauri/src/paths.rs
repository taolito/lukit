use std::fs;
use std::path::PathBuf;

use crate::error::{LukitError, LukitResult};

/// 管理 ~/.lukit/ 本地优先数据目录
#[derive(Debug, Clone)]
pub struct LukitPaths {
    pub root: PathBuf,
    pub cache_dir: PathBuf,
    pub icons_dir: PathBuf,
}

impl LukitPaths {
    pub fn resolve() -> LukitResult<Self> {
        let home = dirs::home_dir().ok_or(LukitError::HomeDirNotFound)?;
        Ok(Self::from_root(home.join(".lukit")))
    }

    pub fn from_root(root: PathBuf) -> Self {
        let cache_dir = root.join(".cache");
        let icons_dir = cache_dir.join("icons");
        Self {
            root,
            cache_dir,
            icons_dir,
        }
    }

    pub fn ensure_dirs(&self) -> LukitResult<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.cache_dir)?;
        fs::create_dir_all(&self.icons_dir)?;
        Ok(())
    }

    pub fn app_index_cache_path(&self) -> PathBuf {
        self.cache_dir.join("app-index.bin")
    }
}
