//! 当前场景文档。

use std::{collections::HashMap, fs::Metadata, io, sync::Arc, time::SystemTime};

use bevy::prelude::Resource;

use crate::{
    wc4::{
        bin::Bin,
        btl::Btl,
        edit::{Change, Target},
        history::History,
    },
    workspace::{
        catalog::{MapEntry, StageEntry},
        rel_path::RelPath,
    },
};

/// 只保留尚未恢复的字段在对应保存点的值。
#[derive(Clone, Debug, Default)]
struct Differences(HashMap<Target, i32>);

impl Differences {
    fn record(&mut self, change: Change) {
        let original = self.0.entry(change.target).or_insert(change.before);
        if *original == change.after {
            self.0.remove(&change.target);
        }
    }
}

/// 替换成功时当前值正好等于输出，之后的实改需独立追踪。
#[derive(Clone, Debug)]
struct PendingOutput {
    bytes: Arc<Vec<u8>>,
    differences: Differences,
}

/// 轮询使用元数据；保存必须比对物理文件的精确内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct FileStamp {
    /// 文件长度。
    pub(crate) len: u64,
    /// 修改时间。
    pub(crate) modified: Option<SystemTime>,
    /// 最后一次确认的原字节。内嵌地图的两个轮询戳共享同一份缓冲区。
    pub(crate) baseline: Arc<Vec<u8>>,
    /// 相对最后确认内容的差异，与历史游标无关。
    differences: Differences,
    /// 替换后尚未同时核实内容和文件戳的输出。
    unverified: Option<PendingOutput>,
}

impl FileStamp {
    /// 基线来自实际交给解析器的字节，而不是重新编码的模型。
    pub(crate) fn loaded(metadata: &Metadata, bytes: Vec<u8>) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            baseline: Arc::new(bytes),
            differences: Differences::default(),
            unverified: None,
        }
    }

    /// 内嵌地形只共享已确认的轮询信息，不复制场景的差异和待核实输出。
    pub(crate) fn polling_copy(&self) -> Self {
        Self {
            len: self.len,
            modified: self.modified,
            baseline: Arc::clone(&self.baseline),
            differences: Differences::default(),
            unverified: None,
        }
    }

    fn record(&mut self, change: Change) {
        self.differences.record(change);
        if let Some(output) = &mut self.unverified {
            output.differences.record(change);
        }
    }

    pub(crate) fn has_unverified(&self) -> bool {
        self.unverified.is_some()
    }

    /// 即使撤回到原值，待核实的替换也须保护。
    pub(crate) fn dirty(&self) -> bool {
        self.has_unverified() || !self.differences.0.is_empty()
    }

    /// 仅在原子替换成功后登记，保留上一个确认基线。
    pub(crate) fn replaced(&mut self, bytes: Arc<Vec<u8>>) {
        self.unverified = Some(PendingOutput {
            bytes,
            differences: Differences::default(),
        });
    }

    /// 取戳失败不能改变两个保存点中的任何一个。
    fn refresh(&mut self, metadata: &Metadata) -> io::Result<()> {
        let modified = metadata.modified()?;
        self.len = metadata.len();
        self.modified = Some(modified);
        Ok(())
    }

    /// 内容与上次输出相符时，同时提升字节和相对该输出的差异。
    pub(crate) fn confirm_output(&mut self, disk: &[u8], metadata: &Metadata) -> io::Result<bool> {
        if self.unverified.as_ref().is_none_or(|output| output.bytes.as_slice() != disk) {
            return Ok(false);
        }
        self.refresh(metadata)?;
        if let Some(output) = self.unverified.take() {
            self.baseline = output.bytes;
            self.differences = output.differences;
        }
        Ok(true)
    }

    /// 磁盘仍为原件时只解除未决状态，保留原有差异。
    pub(crate) fn confirm_baseline(
        &mut self,
        disk: &[u8],
        metadata: &Metadata,
    ) -> io::Result<bool> {
        if self.baseline.as_slice() != disk {
            return Ok(false);
        }
        if self.has_unverified() {
            self.refresh(metadata)?;
            self.unverified = None;
        }
        Ok(true)
    }

    /// 仅供低成本轮询；相同长度和时间戳不代表内容相同。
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
    /// 当前文档的编辑历史，保存不移动游标。
    pub(crate) history: History,
    /// 场景文件状态。
    pub(crate) btl_stamp: FileStamp,
    /// 地图文件状态。
    pub(crate) bin_stamp: FileStamp,
    pub(crate) edit_revision: u64,
    pub(crate) save_feedback: Option<String>,
}

impl StageDocument {
    /// 场景文件包含内嵌地形的全部变更。
    pub(crate) fn btl_dirty(&self) -> bool {
        self.btl_stamp.dirty()
    }

    /// 仅外部地形拥有独立保存点。
    pub(crate) fn bin_dirty(&self) -> bool {
        !self.embedded_terrain && self.bin_stamp.dirty()
    }

    /// 判断是否存在未保存修改或待核实输出。
    pub(crate) fn dirty(&self) -> bool {
        self.btl_dirty() || self.bin_dirty()
    }

    /// 只在替换成功且尚未核实内容与文件戳时暂停轮询。
    pub(crate) fn has_unverified(&self) -> bool {
        self.btl_stamp.has_unverified()
            || (!self.embedded_terrain && self.bin_stamp.has_unverified())
    }

    /// 已实际修改的版本。保存、核实文件戳和视图刷新均不改变此值。
    pub(crate) fn edit_revision(&self) -> u64 {
        self.edit_revision
    }

    /// 上次保存的结果只解释当时的编辑，待核实输出的提示保留到重试。
    pub(crate) fn save_feedback(&self) -> Option<&str> {
        self.save_feedback.as_deref()
    }

    /// 提示外部地图的实际写入路径；目录不完整时不能判定文件独占。
    pub(crate) fn shared_terrain_notice(&self) -> Option<String> {
        self.bin_dirty()
            .then(|| format!("地形将写入 {}，使用同一文件的场景也会受影响。", self.bin_path()))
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

    /// 写入成功后记录一次实改，预览、取消和回放共用，不操作历史。
    pub(crate) fn record_change(&mut self, change: Change) {
        if change.epoch != self.epoch || change.before == change.after {
            return;
        }
        let stamp = if change.target.is_terrain() && !self.embedded_terrain {
            &mut self.bin_stamp
        } else {
            &mut self.btl_stamp
        };
        stamp.record(change);
        self.edit_revision = self.edit_revision.wrapping_add(1);
        if !self.has_unverified() {
            self.save_feedback = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::IVec2;

    use super::*;

    #[test]
    fn differences_keep_each_keys_first_value_until_restored() {
        let mut stamp = FileStamp::default();
        let change = |grid, before, after| Change {
            epoch: 1,
            target: Target::Tile {
                grid,
                field: 0,
            },
            before,
            after,
        };
        stamp.record(change(IVec2::ZERO, 7, 8));
        stamp.record(change(IVec2::ZERO, 8, 9));
        stamp.record(change(IVec2::X, 7, 8));
        stamp.record(change(IVec2::ZERO, 9, 7));
        assert!(stamp.dirty());
        stamp.record(change(IVec2::X, 8, 7));
        assert!(!stamp.dirty());
    }
}
