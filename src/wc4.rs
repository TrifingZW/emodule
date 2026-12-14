//! WC4 地图数据解析与渲染。
//!
//! 该模块提供世界地形（`.bin`）、场景数据（`.btl`）、地图配置与图集资源的
//! 解析，以及六边形地图的渲染。所有文件访问由 Workspace 层负责。

mod attachments;
pub(crate) mod bin;
pub(crate) mod btl;
pub(crate) mod btl_data;
mod codec;
pub(crate) mod config;
pub(crate) mod document;
pub(crate) mod edit;
pub(crate) mod flag;
mod grid;
pub(crate) mod history;
mod numeric;
mod owner;
pub(crate) mod pkm;
pub(crate) mod render;
pub(crate) mod resource;
pub(crate) mod selection;
mod tile;

use edit::Target;

use std::fmt;

use bevy::prelude::*;
use bevy::sprite_render::Material2dPlugin;

use crate::state::SelectedTile;

#[cfg(test)]
pub(crate) use attachments::AttachmentKind;
pub(crate) use attachments::{Attachment, attachments_at, field_names};
pub(crate) use bin::Bin;
pub(crate) use btl::Btl;
pub(crate) use document::StageDocument;
pub(crate) use grid::{INNER_RADIUS, OUTER_RADIUS, grid_to_world};
pub(crate) use owner::TileOwners;
pub(crate) use render::{
    DirtyTiles, Wc4MapSpawned, Z_COUNTRY_BOUNDARIES, Z_GRID, Z_PROVINCE_BOUNDARIES, mark_change,
    refresh_city_names, refresh_tiles, spawn_wc4_map,
};
pub(crate) use resource::{Wc4Assets, load_editor_fallback};
pub(crate) use tile::{TileSummary, province_at, tile_field_names, tile_summary, water_at};

use crate::wc4::render::{
    InstanceMaterial, LandBaseMaterial, SeaMaterial, fit_pending_camera, update_city_label_scale,
    update_selection_marker, update_tile_cursor,
};

/// 规划并立即写入一次字段预览，成功后记录文件差异、刷新范围和手势。
///
/// 输入经字段定义钳制；钳制后没有变化时只返回当前实值。写入、保存点与
/// 历史更新按同一顺序提交，任一前置检查失败都不会留下部分状态。
pub(crate) fn preview_edit(
    document: &mut StageDocument,
    dirty: &mut DirtyTiles,
    epoch: u64,
    gesture: u64,
    target: Target,
    value: i32,
) -> Result<i32, &'static str> {
    let Some(change) = edit::plan(document, epoch, target, value)? else {
        return edit::value(document, target).ok_or("编辑目标已失效");
    };
    edit::apply(document, change)?;
    document.record_change(change);
    mark_change(dirty, change, &document.btl, &document.bin);
    document.history.record(gesture, change);
    Ok(change.after)
}

/// 提交当前手势，使其成为独立的历史步骤。
pub(crate) fn finish_edit(document: &mut StageDocument) {
    document.history.finish();
}

/// 恢复手势起值并丢弃会话；恢复失败时保留手势供重试。
pub(crate) fn cancel_edit(
    document: &mut StageDocument,
    dirty: &mut DirtyTiles,
) -> Result<(), &'static str> {
    let Some(change) = document.history.cancel_candidate() else {
        document.history.cancelled();
        return Ok(());
    };
    edit::apply(document, change)?;
    document.record_change(change);
    mark_change(dirty, change, &document.btl, &document.bin);
    document.history.cancelled();
    Ok(())
}

/// 回放相邻的历史项，只在实际写入成功后移动游标。
pub(crate) fn replay_edit(
    document: &mut StageDocument,
    dirty: &mut DirtyTiles,
    redo: bool,
) -> Result<(), &'static str> {
    document.history.finish();
    let candidate = if redo {
        document.history.redo_candidate()
    } else {
        document.history.undo_candidate()
    };
    let Some(change) = candidate else {
        return Ok(());
    };
    edit::apply(document, change)?;
    document.record_change(change);
    mark_change(dirty, change, &document.btl, &document.bin);
    if redo {
        document.history.redone();
    } else {
        document.history.undone();
    }
    Ok(())
}

/// WC4 数据加载或解析失败。
#[derive(Debug)]
pub(crate) enum Wc4Error {
    /// 文件读取失败。
    Io(std::io::Error),
    /// 二进制数据解码失败。
    Decode(bincode::error::DecodeError),
    /// 二进制数据编码失败。
    Encode(bincode::error::EncodeError),
    /// 文本配置解析失败。
    Config(ini::Error),
    /// 数据内容不满足格式约束。
    Invalid(&'static str),
}

impl fmt::Display for Wc4Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "文件读取失败: {error}"),
            Self::Decode(error) => write!(formatter, "二进制数据解码失败: {error}"),
            Self::Encode(error) => write!(formatter, "二进制数据编码失败: {error}"),
            Self::Config(error) => write!(formatter, "文本配置解析失败: {error}"),
            Self::Invalid(reason) => write!(formatter, "数据内容不合法: {reason}"),
        }
    }
}

impl std::error::Error for Wc4Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Decode(error) => Some(error),
            Self::Encode(error) => Some(error),
            Self::Config(error) => Some(error),
            Self::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for Wc4Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<bincode::error::DecodeError> for Wc4Error {
    fn from(error: bincode::error::DecodeError) -> Self {
        Self::Decode(error)
    }
}

impl From<bincode::error::EncodeError> for Wc4Error {
    fn from(error: bincode::error::EncodeError) -> Self {
        Self::Encode(error)
    }
}

impl From<ini::Error> for Wc4Error {
    fn from(error: ini::Error) -> Self {
        Self::Config(error)
    }
}

/// WC4 地图插件。
///
/// 注册地图材质，并在 Workspace 与场景资源就绪后生成地图实体。
pub(crate) struct Wc4Plugin;

impl Plugin for Wc4Plugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            Material2dPlugin::<InstanceMaterial>::default(),
            Material2dPlugin::<LandBaseMaterial>::default(),
            Material2dPlugin::<SeaMaterial>::default(),
        ))
        .init_resource::<DirtyTiles>()
        .add_systems(Startup, load_editor_fallback)
        .add_systems(
            Update,
            (
                spawn_wc4_map.run_if(not(resource_exists::<Wc4MapSpawned>)),
                update_city_label_scale,
                flag::update_flag_token_scale,
                update_tile_cursor,
                refresh_city_names,
                update_selection_marker.run_if(resource_changed::<SelectedTile>),
                fit_pending_camera,
            ),
        )
        .add_systems(PostUpdate, refresh_tiles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_includes_the_invalid_reason() {
        assert_eq!(Wc4Error::Invalid("测试原因").to_string(), "数据内容不合法: 测试原因");
    }
}

#[cfg(test)]
mod edit_flow_tests {
    use super::*;
    use crate::{
        wc4::{
            bin::{BinInfo, Topography},
            btl_data::Master,
            document::FileStamp,
        },
        workspace::{
            catalog::{MapEntry, StageEntry},
            rel_path::RelPath,
        },
    };

    /// 最小固定布局：1×2 地图，两个地形记录与两个场景字段。
    fn document() -> StageDocument {
        let stage = RelPath::parse("stage/test.btl").unwrap();
        StageDocument {
            epoch: 1,
            stage: StageEntry {
                path: stage.clone(),
                name: "test".into(),
                category: String::new(),
                size: 0,
                header: None,
                supported: true,
            },
            map: MapEntry {
                id: 0,
                name: "test".into(),
                file: RelPath::parse("world.bin").unwrap(),
                pixel_width: 0,
                pixel_height: 0,
            },
            btl: Btl {
                master: Master {
                    map_index: 0,
                    map_width: 2,
                    map_height: 1,
                    total_tiles: 2,
                    ..Default::default()
                },
                province_vec: vec![0; 2],
                belong_vec: vec![0; 2],
                ..Default::default()
            },
            bin: Bin {
                info: BinInfo {
                    width: 2,
                    height: 1,
                    ..Default::default()
                },
                topographies: vec![Topography::default(); 2],
                ..Default::default()
            },
            embedded_terrain: true,
            btl_saveable: true,
            bin_saveable: true,
            history: Default::default(),
            btl_stamp: FileStamp::default(),
            bin_stamp: FileStamp::default(),
            edit_revision: 0,
            save_feedback: None,
        }
    }

    /// 预览、撤销、重做与取消都经过同一次字段应用。
    #[test]
    fn preview_cancel_and_replay_share_one_write_path() {
        let target = Target::Tile {
            grid: IVec2::ZERO,
            field: 0,
        };
        let mut document = document();
        let mut dirty = DirtyTiles::default();

        assert_eq!(preview_edit(&mut document, &mut dirty, 1, 1, target, 2), Ok(2));
        assert_eq!(edit::value(&document, target), Some(2));
        assert!(document.btl_dirty());
        assert!(!document.bin_dirty());
        finish_edit(&mut document);

        replay_edit(&mut document, &mut dirty, false).unwrap();
        assert_eq!(edit::value(&document, target), Some(0));
        replay_edit(&mut document, &mut dirty, true).unwrap();
        assert_eq!(edit::value(&document, target), Some(2));

        assert_eq!(preview_edit(&mut document, &mut dirty, 1, 2, target, 3), Ok(3));
        assert_eq!(preview_edit(&mut document, &mut dirty, 1, 2, target, 4), Ok(4));
        finish_edit(&mut document);
        replay_edit(&mut document, &mut dirty, false).unwrap();
        assert_eq!(edit::value(&document, target), Some(2));

        assert_eq!(preview_edit(&mut document, &mut dirty, 1, 3, target, 5), Ok(5));
        cancel_edit(&mut document, &mut dirty).unwrap();
        assert_eq!(edit::value(&document, target), Some(2));
    }

    /// 旧代次请求在共享入口被拒绝，不写入或推进修订。
    #[test]
    fn stale_preview_is_rejected() {
        let target = Target::Tile {
            grid: IVec2::ZERO,
            field: 0,
        };
        let mut document = document();
        let mut dirty = DirtyTiles::default();
        let revision = document.edit_revision();

        assert!(preview_edit(&mut document, &mut dirty, 2, 1, target, 2).is_err());
        assert_eq!(edit::value(&document, target), Some(0));
        assert_eq!(document.edit_revision(), revision);
    }
}
