//! Workspace 目录探测与文件访问。

use bevy::prelude::Resource;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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
        Ok(read_bounded(&self.resolve(path))?.0)
    }

    /// 用同一个文件句柄读取实际字节和元数据。保存用的物理文件不能是链接。
    pub(super) fn read_target(
        &self,
        path: &RelPath,
    ) -> Result<(Vec<u8>, Metadata), WorkspaceError> {
        let full = self.resolve(path);
        self.target_metadata(&full)?;
        read_bounded(&full)
    }

    fn target_metadata(&self, full: &Path) -> Result<Metadata, WorkspaceError> {
        self.ensure_inside(full)?;
        let metadata = fs::symlink_metadata(full)
            .map_err(|error| WorkspaceError::at(full, error.to_string()))?;
        if is_link(&metadata) || !metadata.is_file() {
            return Err(WorkspaceError::at(full, "目标不是普通文件或是链接"));
        }
        check_size(full, metadata.len())?;
        Ok(metadata)
    }

    /// 不截断目标。使用实际打开权限和同目录独占创建检查文件及父目录可写，
    /// 全批预留完成前不写入数据。已有临时文件（包括链接）一律不复用。
    pub(super) fn reserve_replace(
        &self,
        path: &RelPath,
    ) -> Result<AtomicReplace<'_>, WorkspaceError> {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let full = self.resolve(path);
        let metadata = self.target_metadata(&full)?;
        if metadata.permissions().readonly() {
            return Err(WorkspaceError::at(&full, "文件为只读"));
        }
        OpenOptions::new()
            .write(true)
            .open(&full)
            .map_err(|error| WorkspaceError::at(&full, format!("目标不可写: {error}")))?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        for _ in 0..32 {
            let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temp = full.with_file_name(format!(".emodule-{}-{serial}.tmp", std::process::id()));
            match options.open(&temp) {
                Ok(file) => {
                    return Ok(AtomicReplace {
                        workspace: self,
                        target: full,
                        temp: Some(temp),
                        file: Some(file),
                        permissions: metadata.permissions(),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(WorkspaceError::at(
                        &full,
                        format!("不能创建同目录临时文件: {error}"),
                    ));
                }
            }
        }
        Err(WorkspaceError::at(full, "无法预留唯一的同目录临时文件"))
    }

    /// 以打开时的 canonical 根为边界，不跟随被调换的根或祖先链接。
    fn ensure_inside(&self, path: &Path) -> Result<(), WorkspaceError> {
        let parent = path.parent().ok_or_else(|| WorkspaceError::at(path, "目标文件没有父目录"))?;
        let relative = parent
            .strip_prefix(&self.assets_root)
            .map_err(|_| WorkspaceError::at(path, "目标路径位于 Workspace 之外"))?;
        let mut dir = self.assets_root.clone();
        for component in std::iter::once(None).chain(relative.iter().map(Some)) {
            if let Some(component) = component {
                dir.push(component);
            }
            let metadata = fs::symlink_metadata(&dir)
                .map_err(|error| WorkspaceError::at(&dir, error.to_string()))?;
            if is_link(&metadata) || !metadata.is_dir() {
                return Err(WorkspaceError::at(&dir, "目标父目录不是普通目录或是链接"));
            }
        }
        let canonical = dunce::canonicalize(parent)
            .map_err(|error| WorkspaceError::at(parent, error.to_string()))?;
        if !canonical.starts_with(&self.assets_root) {
            return Err(WorkspaceError::at(path, "目标路径位于 Workspace 之外"));
        }
        Ok(())
    }
}

/// Windows 的目录联接也是重解析点，不一定表现为普通符号链接。
fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn check_size(path: &Path, len: u64) -> Result<(), WorkspaceError> {
    if len > super::MAX_FILE_SIZE {
        Err(WorkspaceError::at(path, "文件超过 512 MB 安全上限"))
    } else {
        Ok(())
    }
}

fn read_bounded(full: &Path) -> Result<(Vec<u8>, Metadata), WorkspaceError> {
    let at = |error: io::Error| WorkspaceError::at(full, error.to_string());
    let mut file = File::open(full).map_err(at)?;
    let metadata = file.metadata().map_err(at)?;
    if !metadata.is_file() {
        return Err(WorkspaceError::at(full, "目标不是普通文件"));
    }
    check_size(full, metadata.len())?;
    let mut bytes = Vec::new();
    (&mut file).take(super::MAX_FILE_SIZE + 1).read_to_end(&mut bytes).map_err(at)?;
    check_size(full, bytes.len() as u64)?;
    let metadata = file.metadata().map_err(at)?;
    if metadata.len() != bytes.len() as u64 {
        return Err(WorkspaceError::at(full, "读取期间文件长度发生变化"));
    }
    Ok((bytes, metadata))
}

/// 只清理本次独占创建、尚未提交的临时文件。
pub(super) struct AtomicReplace<'a> {
    workspace: &'a Workspace,
    target: PathBuf,
    temp: Option<PathBuf>,
    file: Option<File>,
    permissions: fs::Permissions,
}

impl AtomicReplace<'_> {
    pub(super) fn write_atomic(
        mut self,
        bytes: &[u8],
        recheck: impl FnOnce() -> Result<(), WorkspaceError>,
    ) -> Result<(), WorkspaceError> {
        check_size(&self.target, bytes.len() as u64)?;
        let mut file = self.file.take().expect("reserved file");
        file.write_all(bytes)
            .and_then(|()| file.set_permissions(self.permissions.clone()))
            .and_then(|()| file.sync_all())
            .map_err(|error| {
                WorkspaceError::at(&self.target, format!("临时文件写入失败: {error}"))
            })?;
        drop(file);
        // 在耗时的临时文件写入之后、rename 之前复核；这不是跨进程锁。
        let temp = self.temp.as_ref().expect("reserved path");
        if self.workspace.target_metadata(temp)?.len() != bytes.len() as u64 {
            return Err(WorkspaceError::at(temp, "临时文件已发生变化"));
        }
        recheck()?;
        fs::rename(temp, &self.target)
            .map_err(|error| WorkspaceError::at(&self.target, format!("替换失败: {error}")))?;
        self.temp = None;
        Ok(())
    }
}

impl Drop for AtomicReplace<'_> {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(temp) = &self.temp
            && self.workspace.ensure_inside(temp).is_ok()
        {
            let _ = fs::remove_file(temp);
        }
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
    fn failed_recheck_preserves_target_and_cleans_reservation() {
        let root = temp_workspace("failed-recheck");
        let workspace = Workspace::open(&root).unwrap();
        let path = RelPath::parse("world.bin").unwrap();
        let replacement = workspace.reserve_replace(&path).unwrap();
        let temp = replacement.temp.clone().unwrap();
        let result = replacement.write_atomic(b"new", || Err(WorkspaceError::new("内容冲突")));
        assert!(result.is_err());
        assert!(!temp.exists());
        assert!(workspace.read_target(&path).unwrap().0.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn target_reads_and_reservations_reject_oversize_files() {
        let root = temp_workspace("too-large");
        let workspace = Workspace::open(&root).unwrap();
        let path = RelPath::parse("world.bin").unwrap();
        File::options()
            .write(true)
            .open(workspace.resolve(&path))
            .unwrap()
            .set_len(crate::workspace::MAX_FILE_SIZE + 1)
            .unwrap();
        assert!(workspace.read_target(&path).is_err());
        assert!(workspace.reserve_replace(&path).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn target_reads_and_reservations_reject_links() {
        use std::os::unix::fs::symlink;

        let root = temp_workspace("linked-target");
        let workspace = Workspace::open(&root).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("stage.btl"), b"unchanged").unwrap();
        symlink(&outside, workspace.assets_root.join("linked")).unwrap();
        symlink(outside.join("stage.btl"), workspace.assets_root.join("leaf.btl")).unwrap();
        for name in ["linked/stage.btl", "leaf.btl"] {
            let path = RelPath::parse(name).unwrap();
            assert!(workspace.read_target(&path).is_err());
            assert!(workspace.reserve_replace(&path).is_err());
        }
        assert_eq!(fs::read(outside.join("stage.btl")).unwrap(), b"unchanged");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn write_atomic_replaces_existing_file() {
        let root = temp_workspace("write");
        let workspace = Workspace::open(&root).unwrap();
        let path = RelPath::parse("stage/test.btl").unwrap();
        let full = workspace.resolve(&path);

        fs::write(&full, b"old").unwrap();
        workspace.reserve_replace(&path).unwrap().write_atomic(b"new", || Ok(())).unwrap();

        assert_eq!(fs::read(&full).unwrap(), b"new");

        let _ = fs::remove_dir_all(root);
    }
}
