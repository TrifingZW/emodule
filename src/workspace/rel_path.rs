//! 工作区内相对路径。

use std::{
    ffi::OsStr,
    fmt,
    path::{Component, Path, PathBuf},
    str::FromStr,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 相对于游戏资源根目录的路径。
///
/// 只允许普通组件，拒绝绝对路径、盘符、`..` 与空路径，保证所有 MOD 文件访问
/// 都被限制在 Workspace 内。
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct RelPath(PathBuf);

impl RelPath {
    /// 从字符串创建相对路径，同时接受 `/` 与 `\` 分隔符。
    pub(crate) fn parse(raw: &str) -> Result<Self, RelPathError> {
        if raw.is_empty() || raw.contains('\0') {
            return Err(RelPathError(raw.to_owned()));
        }

        Self::from_path(Path::new(&raw.replace('\\', "/")))
    }

    /// 从路径创建相对路径。
    pub(crate) fn from_path(path: &Path) -> Result<Self, RelPathError> {
        let mut normalized = PathBuf::new();

        for component in path.components() {
            match component {
                Component::Normal(part) => {
                    // 非 Windows 主机把 `C:` 解析为普通组件；同时 `PathBuf::push`
                    // 会把形如 `a:` 的组件当作盘符路径。统一拒绝，保证各平台判定一致。
                    if has_drive_prefix(part) {
                        return Err(RelPathError(path.display().to_string()));
                    }
                    normalized.push(part);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(RelPathError(path.display().to_string()));
                }
            }
        }

        if normalized.as_os_str().is_empty() {
            return Err(RelPathError(path.display().to_string()));
        }

        Ok(Self(normalized))
    }

    /// 返回底层路径。
    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }

    /// 返回使用 `/` 分分隔的展示文本。
    pub(crate) fn display(&self) -> String {
        self.0
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => Some(part.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/")
    }

    /// 返回文件名。
    pub(crate) fn file_name(&self) -> Option<&str> {
        self.0.file_name().and_then(|name| name.to_str())
    }

    /// 返回文件扩展名（小写）。
    pub(crate) fn extension(&self) -> Option<String> {
        self.0.extension().and_then(|extension| extension.to_str()).map(str::to_ascii_lowercase)
    }

    /// 返回父目录。
    pub(crate) fn parent(&self) -> Option<Self> {
        let parent = self.0.parent()?.to_path_buf();

        (!parent.as_os_str().is_empty()).then_some(Self(parent))
    }

    /// 替换扩展名。
    pub(crate) fn with_extension(&self, extension: &str) -> Self {
        let mut path = self.0.clone();
        path.set_extension(extension);

        Self(path)
    }
}

/// 判断路径组件是否以 Windows 盘符开头。
fn has_drive_prefix(part: &OsStr) -> bool {
    let bytes = part.as_encoded_bytes();

    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

impl fmt::Display for RelPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display())
    }
}

impl FromStr for RelPath {
    type Err = RelPathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for RelPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display())
    }
}

impl<'de> Deserialize<'de> for RelPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;

        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

/// 相对路径不合法。
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RelPathError(pub(crate) String);

impl fmt::Display for RelPathError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "路径必须位于工作区内且不能包含 `..`: {}", self.0)
    }
}

impl std::error::Error for RelPathError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_separators_and_current_directory() {
        let path = RelPath::parse("./stage\\conquest1.btl").unwrap();

        assert_eq!(path.display(), "stage/conquest1.btl");
        assert_eq!(path.extension().as_deref(), Some("btl"));
    }

    #[test]
    fn rejects_paths_outside_the_workspace() {
        for raw in ["", "..", "../world.bin", "/world.bin", "stage/../../world.bin"] {
            assert!(RelPath::parse(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn rejects_drive_like_components_on_every_platform() {
        for raw in ["C:\\world.bin", "c:\\world.bin", "C:world.bin", "stage/a:b.btl"] {
            assert!(RelPath::parse(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn replaces_extensions() {
        let path = RelPath::parse("terrain_hd.png").unwrap();

        assert_eq!(path.with_extension("webp").display(), "terrain_hd.webp");
    }
}
