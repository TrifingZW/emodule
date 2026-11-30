//! Workspace 错误类型。

use std::path::PathBuf;

/// Workspace 操作失败。
#[derive(Clone, Debug)]
pub(crate) struct WorkspaceError {
    /// 错误原因。
    pub(crate) message: String,
    /// 相关路径。
    pub(crate) path: Option<PathBuf>,
}

impl WorkspaceError {
    /// 创建不带路径的错误。
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            path: None,
        }
    }

    /// 创建带路径的错误。
    pub(crate) fn at(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            path: Some(path.into()),
        }
    }

    /// 为错误补充路径。
    pub(crate) fn with_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path.get_or_insert_with(|| path.into());
        self
    }
}

impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.path {
            Some(path) => write!(formatter, "{}: {}", path.display(), self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

impl std::error::Error for WorkspaceError {}

impl From<std::io::Error> for WorkspaceError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}
