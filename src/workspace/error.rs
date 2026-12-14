//! Workspace 错误类型。

use std::{fmt, path::PathBuf};

use super::rel_path::RelPath;

/// 上次输出的核实结果与本次写入结果互不替代。
#[derive(Clone, Copy, Debug)]
pub(super) struct SaveStatus {
    pub(super) previous_verified: bool,
    pub(super) current: WriteStatus,
}

/// 单个物理文件的写入结果。
#[derive(Clone, Copy, Debug)]
pub(super) enum WriteStatus {
    NotWritten,
    Written,
    Unverified,
    Unchanged,
}

impl fmt::Display for SaveStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.current {
            WriteStatus::NotWritten => "未写",
            WriteStatus::Written => "已写",
            WriteStatus::Unverified => "已替换，待核实",
            WriteStatus::Unchanged => "无需写入（与基线一致）",
        })?;
        if self.previous_verified {
            formatter.write_str("（上次输出已核实）")?;
        }
        Ok(())
    }
}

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

    /// 错误和文档反馈共用这一份结果；显示地图表解析出的相对路径。
    pub(super) fn save<'a>(
        targets: impl Iterator<Item = (&'a RelPath, SaveStatus)>,
        failed: usize,
        cause: Self,
    ) -> Self {
        let results = targets
            .enumerate()
            .map(|(index, (path, status))| {
                if index == failed {
                    format!("{path}：{status}（{}）", cause.message)
                } else {
                    format!("{path}：{status}")
                }
            })
            .collect::<Vec<_>>();
        Self::new(results.join("；"))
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
