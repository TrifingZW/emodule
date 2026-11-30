//! Workspace 目录探测与文件访问。

use bevy::prelude::Resource;
use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{error::WorkspaceError, rel_path::RelPath};

/// Workspace 的游戏资源根目录形态。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WorkspaceKind {
    /// 用户选择了包含 `assets/` 的解包 APK 根目录。
    ApkRoot,
    /// 用户直接选择了 assets 目录。
    AssetsRoot,
}

/// 已打开的 Workspace。
#[derive(Clone, Debug, Resource)]
pub(crate) struct Workspace {
    /// 以 canonical assets 根计算的身份。
    pub(crate) id: String,
    /// 用户选择的目录。
    pub(crate) selected_root: PathBuf,
    /// 游戏资源根。
    pub(crate) assets_root: PathBuf,
    /// 目录形态。
    pub(crate) kind: WorkspaceKind,
    /// 面向用户的名称。
    pub(crate) name: String,
}

impl Workspace {
    /// 探测并打开 Workspace。
    pub(crate) fn open(selected: &Path) -> Result<Self, WorkspaceError> {
        let selected_root = dunce::canonicalize(selected)
            .map_err(|error| WorkspaceError::at(selected, format!("无法访问所选目录: {error}")))?;

        if !selected_root.is_dir() {
            return Err(WorkspaceError::at(selected_root, "所选路径不是目录"));
        }

        let nested = selected_root.join("assets");
        let nested_valid = nested.is_dir() && looks_like_assets(&nested);
        let direct_valid = looks_like_assets(&selected_root);

        let (assets_root, kind) = match (nested_valid, direct_valid) {
            (true, true) => {
                return Err(WorkspaceError::at(
                    selected_root,
                    "目录同时包含 assets 子目录与游戏资源文件，无法确定资源根",
                ));
            }
            (true, false) => (nested, WorkspaceKind::ApkRoot),
            (false, true) => (selected_root.clone(), WorkspaceKind::AssetsRoot),
            (false, false) => {
                return Err(WorkspaceError::at(
                    selected_root,
                    "未找到 WC4 资源目录：请选择解包 APK 根目录或 assets 目录",
                ));
            }
        };

        let assets_root = dunce::canonicalize(&assets_root).map_err(|error| {
            WorkspaceError::at(&assets_root, format!("无法访问资源目录: {error}"))
        })?;

        if !assets_root.join("stage").is_dir() {
            return Err(WorkspaceError::at(&assets_root, "资源目录缺少 stage 子目录"));
        }

        let id = workspace_id(&assets_root);
        let name = workspace_name(&selected_root, &assets_root);

        Ok(Self {
            id,
            selected_root,
            assets_root,
            kind,
            name,
        })
    }

    /// 返回资源文件的绝对路径。
    pub(crate) fn resolve(&self, path: &RelPath) -> PathBuf {
        self.assets_root.join(path.as_path())
    }

    /// 判断资源文件是否存在。
    pub(crate) fn exists(&self, path: &RelPath) -> bool {
        self.resolve(path).is_file()
    }

    /// 按大小写不敏感的方式查找实际文件。
    pub(crate) fn find(&self, path: &RelPath) -> Option<RelPath> {
        if self.exists(path) {
            return Some(path.clone());
        }

        let name = path.file_name()?;
        let directory = match path.parent() {
            Some(parent) => self.resolve(&parent),
            None => self.assets_root.clone(),
        };
        let entries = fs::read_dir(directory).ok()?;

        for entry in entries.flatten() {
            let entry_name = entry.file_name();
            let Some(entry_name) = entry_name.to_str() else {
                continue;
            };

            if entry_name.eq_ignore_ascii_case(name) {
                let entry_path = entry.path();
                let relative = entry_path.strip_prefix(&self.assets_root).ok()?;

                return RelPath::from_path(relative).ok();
            }
        }

        None
    }

    /// 读取资源文件。
    pub(crate) fn read(&self, path: &RelPath) -> Result<Vec<u8>, WorkspaceError> {
        let full = self.resolve(path);
        let metadata =
            fs::metadata(&full).map_err(|error| WorkspaceError::at(&full, error.to_string()))?;

        if metadata.len() > super::MAX_FILE_SIZE {
            return Err(WorkspaceError::at(full, "文件超过 512 MB 安全上限"));
        }

        let bytes =
            fs::read(&full).map_err(|error| WorkspaceError::at(&full, error.to_string()))?;
        if bytes.len() as u64 > super::MAX_FILE_SIZE {
            return Err(WorkspaceError::at(&full, "文件超过 512 MB 安全上限"));
        }

        Ok(bytes)
    }

    /// 将资源文件写回 Workspace。
    ///
    /// 写入使用同目录临时文件并原子替换；目标路径会再次校验位于资源根内。
    pub(crate) fn write_atomic(&self, path: &RelPath, bytes: &[u8]) -> Result<(), WorkspaceError> {
        let full = self.resolve(path);
        self.ensure_inside(&full)?;
        if fs::symlink_metadata(&full)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(WorkspaceError::at(&full, "拒绝写入符号链接文件"));
        }

        let parent =
            full.parent().ok_or_else(|| WorkspaceError::at(&full, "目标文件没有父目录"))?;
        fs::create_dir_all(parent)
            .map_err(|error| WorkspaceError::at(parent, error.to_string()))?;

        let temp = full.with_file_name(format!(
            ".{}.tmp",
            full.file_name().and_then(|name| name.to_str()).unwrap_or("emodule")
        ));

        fs::write(&temp, bytes).map_err(|error| WorkspaceError::at(&temp, error.to_string()))?;

        fs::rename(&temp, &full).map_err(|error| {
            let _ = fs::remove_file(&temp);
            WorkspaceError::at(&full, error.to_string())
        })?;

        Ok(())
    }

    /// 检查路径位于资源根内。
    pub(crate) fn ensure_inside(&self, path: &Path) -> Result<(), WorkspaceError> {
        let parent = path.parent().unwrap_or(path);
        let canonical_parent = dunce::canonicalize(parent)
            .map_err(|error| WorkspaceError::at(parent, error.to_string()))?;
        let root =
            dunce::canonicalize(&self.assets_root).unwrap_or_else(|_| self.assets_root.clone());

        if !canonical_parent.starts_with(&root) {
            return Err(WorkspaceError::at(path, "目标路径位于 Workspace 之外"));
        }

        Ok(())
    }
}

/// 判断目录是否具备 WC4 资源特征。
fn looks_like_assets(path: &Path) -> bool {
    path.join("stage").is_dir()
        && (path.join("config").is_dir()
            || path.join("world.bin").is_file()
            || path.join("terrain_hd.xml").is_file()
            || path.join("terrain.xml").is_file())
}

/// 计算稳定的 Workspace 身份。
pub(crate) fn workspace_id(assets_root: &Path) -> String {
    let text = assets_root.to_string_lossy();

    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

/// 计算 Workspace 展示名。
fn workspace_name(selected_root: &Path, assets_root: &Path) -> String {
    if assets_root.file_name().and_then(|name| name.to_str()) == Some("assets")
        && let Some(name) = assets_root
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
        && !name.is_empty()
    {
        return name.to_owned();
    }

    selected_root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Workspace")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn temp_workspace(name: &str) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("emodule-workspace-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets/stage")).unwrap();
        fs::create_dir_all(root.join("assets/config")).unwrap();
        fs::write(root.join("assets/world.bin"), []).unwrap();

        root
    }

    #[test]
    fn detects_apk_root_and_assets_root_as_the_same_workspace() {
        let root = temp_workspace("detect");
        let apk = Workspace::open(&root).unwrap();
        let assets = Workspace::open(&root.join("assets")).unwrap();

        assert_eq!(apk.kind, WorkspaceKind::ApkRoot);
        assert_eq!(assets.kind, WorkspaceKind::AssetsRoot);
        assert_eq!(apk.id, assets.id);
        assert_eq!(apk.assets_root, assets.assets_root);
        assert_eq!(apk.name, assets.name);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_directories_without_game_assets() {
        let root = std::env::temp_dir().join(format!("emodule-empty-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        assert!(Workspace::open(&root).is_err());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn write_atomic_replaces_existing_file() {
        let root = temp_workspace("write");
        let workspace = Workspace::open(&root).unwrap();
        let path = RelPath::parse("stage/test.btl").unwrap();
        let full = workspace.resolve(&path);

        fs::write(&full, b"old").unwrap();
        workspace.write_atomic(&path, b"new").unwrap();

        assert_eq!(fs::read(&full).unwrap(), b"new");

        let _ = fs::remove_dir_all(root);
    }
}
