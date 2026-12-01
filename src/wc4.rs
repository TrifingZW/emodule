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
pub(crate) mod flag;
mod grid;
mod numeric;
mod owner;
pub(crate) mod pkm;
pub(crate) mod render;
pub(crate) mod resource;
pub(crate) mod selection;
mod tile;

use std::fmt;

use bevy::prelude::*;
use bevy::sprite_render::Material2dPlugin;

use crate::state::SelectedTile;

pub(crate) use attachments::{
    Attachment, attachments_at, field_names, field_value, set_field_value,
};
pub(crate) use bin::Bin;
pub(crate) use btl::Btl;
pub(crate) use document::StageDocument;
pub(crate) use grid::{INNER_RADIUS, OUTER_RADIUS, grid_to_world};
pub(crate) use owner::TileOwners;
pub(crate) use render::{
    DirtyTiles, Wc4MapSpawned, Z_COUNTRY_BOUNDARIES, Z_GRID, Z_PROVINCE_BOUNDARIES,
    refresh_city_names, refresh_tiles, spawn_wc4_map,
};
pub(crate) use resource::{CityKey, ImageFrame, Wc4Assets, load_editor_fallback};
pub(crate) use tile::{
    TileSummary, province_at, set_tile_field, tile_field_names, tile_field_value, tile_summary,
    water_at,
};

use crate::wc4::render::{
    InstanceMaterial, LandBaseMaterial, SeaMaterial, fit_pending_camera, update_city_label_scale,
    update_selection_marker, update_tile_cursor,
};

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
