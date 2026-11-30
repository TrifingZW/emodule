//! 当前场景文档。

use std::time::SystemTime;

use bevy::prelude::Resource;

use crate::{
    wc4::{bin::Bin, btl::Btl},
    workspace::{
        catalog::{MapEntry, StageEntry},
        rel_path::RelPath,
    },
};

/// 文件状态快照。
#[derive(Clone, Debug)]
pub(crate) struct FileStamp {
    /// 文件长度。
    pub(crate) len: u64,
    /// 修改时间。
    pub(crate) modified: Option<SystemTime>,
}

impl FileStamp {
    /// 从元数据创建。
    pub(crate) fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }

    /// 判断文件是否仍与加载时一致。
    pub(crate) fn matches(&self, metadata: &std::fs::Metadata) -> bool {
        self.len == metadata.len() && self.modified == metadata.modified().ok()
    }
}

/// 当前打开的场景及其文件状态。
#[derive(Resource)]
pub(crate) struct StageDocument {
    /// Stage 代际。
    pub(crate) epoch: u64,
    /// 场景目录项。
    pub(crate) stage: StageEntry,
    /// 当前地图。
    pub(crate) map: MapEntry,
    /// 场景数据。
    pub(crate) btl: Btl,
    /// 世界地形数据。
    pub(crate) bin: Bin,
    /// 地形是否内嵌在场景文件中（地图序号为 0 的场景）。
    pub(crate) embedded_terrain: bool,
    /// 场景文件是否支持无损保存。
    pub(crate) btl_saveable: bool,
    /// 地图文件是否支持无损保存。
    pub(crate) bin_saveable: bool,
    /// 场景数据是否有未保存修改。
    pub(crate) btl_dirty: bool,
    /// 地形数据是否有未保存修改。
    pub(crate) bin_dirty: bool,
    /// 场景文件状态。
    pub(crate) btl_stamp: FileStamp,
    /// 地图文件状态。
    pub(crate) bin_stamp: FileStamp,
}

impl StageDocument {
    /// 判断是否存在未保存修改。
    pub(crate) fn dirty(&self) -> bool {
        self.btl_dirty || self.bin_dirty
    }

    /// 返回场景展示名称。
    pub(crate) fn label(&self) -> &str {
        &self.stage.name
    }

    /// 返回场景文件路径。
    pub(crate) fn btl_path(&self) -> &RelPath {
        &self.stage.path
    }

    /// 返回地图文件路径。
    pub(crate) fn bin_path(&self) -> &RelPath {
        &self.map.file
    }

    /// 标记地形脏。
    pub(crate) fn mark_bin_dirty(&mut self) {
        if self.embedded_terrain {
            self.mark_btl_dirty();
        } else if self.bin_saveable {
            self.bin_dirty = true;
        }
    }

    /// 标记场景脏。
    pub(crate) fn mark_btl_dirty(&mut self) {
        if self.btl_saveable {
            self.btl_dirty = true;
        }
    }
}
