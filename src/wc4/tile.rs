//! 地块信息与可编辑字段。

use bevy::prelude::*;

use crate::wc4::{
    bin::Bin,
    btl::Btl,
    btl_data::Master,
    grid::grid_to_index,
    numeric::{Field, Number, field},
};

/// 地形按世界坐标定位，场景字段各自按数组长度选择布局。
enum TileField {
    Terrain(Field<Bin>),
    Scene {
        len: fn(&Btl) -> usize,
        field: Field<Btl>,
    },
}

/// 按检查器顺序生成字段名称和对应的存储访问器。
macro_rules! tile_fields {
    (
        terrain { $( $label:literal: $member:ident ),+ $(,)? }
        scene { $( $name:literal: $list:ident ),+ $(,)? }
    ) => {
        const TILE_FIELDS: &[&str] = &[$($label,)+ $($name,)+];
        const FIELDS: &[TileField] = &[
            $(TileField::Terrain(field!(topographies.$member)),)+
            $(TileField::Scene {
                len: |btl| btl.$list.len(),
                field: field!($list),
            },)+
        ];
    };
}

tile_fields! {
    terrain {
        "Terrain": r#type,
        "Terrain Id": id,
        "Offset X": x,
        "Offset Y": y,
        "Decoration A": decoration_a,
        "Decoration A Id": decoration_a_id,
        "Decoration A Offset X": decoration_a_x,
        "Decoration A Offset Y": decoration_a_y,
        "Decoration B": decoration_b,
        "Decoration B Id": decoration_b_id,
        "Decoration B Offset X": decoration_b_x,
        "Decoration B Offset Y": decoration_b_y,
    }
    scene {
        "Province": province_vec,
        "Belong": belong_vec,
    }
}

/// 选中地块的只读摘要。
pub(crate) struct TileSummary {
    /// 网格坐标。
    pub(crate) grid: IVec2,
    /// 地图绝对坐标。
    pub(crate) map: IVec2,
    /// 水域标记。
    pub(crate) water: bool,
    /// 道路标记。
    pub(crate) road: bool,
    /// 海岸标记。
    pub(crate) coast: bool,
}

/// 汇总地块信息。
///
/// 网格坐标无效或地图数据尚未加载时返回 `None`。
pub(crate) fn tile_summary(btl: &Btl, bin: &Bin, grid: IVec2) -> Option<TileSummary> {
    let map = map_position(&btl.master, grid)?;
    let topography = bin.topography(map.x, map.y)?;

    Some(TileSummary {
        grid,
        map,
        water: topography.r#type == 1,
        road: topography.road != 0,
        coast: topography.coast != 0,
    })
}

/// 返回地块可编辑字段的名称。
pub(crate) fn tile_field_names() -> &'static [&'static str] {
    TILE_FIELDS
}

/// 返回地块所属省份，坐标或数据不可用时返回 `None`。
pub(crate) fn province_at(btl: &Btl, bin: &Bin, grid: IVec2) -> Option<i16> {
    btl.province_vec.get(scene_index_for(btl, bin, grid, btl.province_vec.len())?).copied()
}

/// 返回地块所属国家，坐标或数据不可用时返回 `None`。
pub(crate) fn belong_at(btl: &Btl, bin: &Bin, grid: IVec2) -> Option<u8> {
    btl.belong_vec.get(scene_index_for(btl, bin, grid, btl.belong_vec.len())?).copied()
}

/// 返回地块是否为水域。
///
/// 地形数据缺失或坐标越界时同样视为水域，与地块遮罩的约定一致。
pub(crate) fn water_at(btl: &Btl, bin: &Bin, grid: IVec2) -> bool {
    let Some(map) = map_position(&btl.master, grid) else {
        return true;
    };

    bin.topography(map.x, map.y).is_none_or(|topography| topography.r#type == 1)
}

/// 字段是否来自地形记录；未知字段不属于地形。
pub(super) fn is_terrain(field: usize) -> bool {
    matches!(FIELDS.get(field), Some(TileField::Terrain(_)))
}

/// 将场景格定位到指定字段的原始记录。
fn locate(btl: &Btl, bin: &Bin, grid: IVec2, field: usize) -> Option<(&'static TileField, usize)> {
    let field = FIELDS.get(field)?;
    let index = match field {
        TileField::Terrain(_) => topography_index(btl, bin, grid)?,
        TileField::Scene {
            len,
            ..
        } => scene_index_for(btl, bin, grid, len(btl))?,
    };
    Some((field, index))
}

/// 读取地块字段的实值和类型范围。
pub(super) fn number(btl: &Btl, bin: &Bin, grid: IVec2, field: usize) -> Option<Number> {
    let (field, index) = locate(btl, bin, grid, field)?;
    match field {
        TileField::Terrain(field) => (field.read)(bin, index),
        TileField::Scene {
            field,
            ..
        } => (field.read)(btl, index),
    }
}

/// 读取地块字段，坐标、记录或字段无效时返回 `None`。
pub(crate) fn tile_field_value(btl: &Btl, bin: &Bin, grid: IVec2, field: usize) -> Option<i32> {
    Some(number(btl, bin, grid, field)?.value)
}

/// 写入地块字段，越界输入限制到类型边界，定位失败时不写入。
pub(crate) fn set_tile_field(
    btl: &mut Btl,
    bin: &mut Bin,
    grid: IVec2,
    field: usize,
    value: i32,
) -> bool {
    let Some((field, index)) = locate(btl, bin, grid, field) else {
        return false;
    };
    match field {
        TileField::Terrain(field) => (field.write)(bin, index, value).is_some(),
        TileField::Scene {
            field,
            ..
        } => (field.write)(btl, index, value).is_some(),
    }
}

/// 将网格坐标换算为地图绝对坐标，坐标超出地图范围时返回 `None`。
pub(super) fn map_position(master: &Master, grid: IVec2) -> Option<IVec2> {
    if master.map_capture_x < 0
        || master.map_capture_y < 0
        || !(0..master.map_width).contains(&grid.x)
        || !(0..master.map_height).contains(&grid.y)
    {
        return None;
    }

    Some(IVec2::new(
        master.map_capture_x.checked_add(grid.x)?,
        master.map_capture_y.checked_add(grid.y)?,
    ))
}

/// 将地图绝对坐标换算为地图区域内的网格坐标，越界时返回 `None`。
pub(super) fn grid_position(master: &Master, map: IVec2) -> Option<IVec2> {
    let grid = IVec2::new(
        map.x.checked_sub(master.map_capture_x)?,
        map.y.checked_sub(master.map_capture_y)?,
    );

    map_position(master, grid)?;

    Some(grid)
}

/// 返回网格坐标在地形数据中的行优先索引。
///
/// 索引按世界宽度计算，与地形数据以及依附对象的坐标一致。
pub(super) fn tile_index(btl: &Btl, bin: &Bin, grid: IVec2) -> Option<i32> {
    i32::try_from(topography_index(btl, bin, grid)?).ok()
}

/// 校验场景截取范围以及目标地形记录，返回世界下标。
fn topography_index(btl: &Btl, bin: &Bin, grid: IVec2) -> Option<usize> {
    let master = &btl.master;
    let map = map_position(master, grid)?;
    if master.map_capture_x.checked_add(master.map_width)? > bin.info.width
        || master.map_capture_y.checked_add(master.map_height)? > bin.info.height
    {
        return None;
    }

    let index = bin.index(map.x, map.y)?;
    bin.topographies.get(index)?;
    Some(index)
}

/// 完整世界表用世界下标，场景表及其尾垫用场景下标。
fn scene_index_for(btl: &Btl, bin: &Bin, grid: IVec2, length: usize) -> Option<usize> {
    let world = topography_index(btl, bin, grid)?;
    let world_width = usize::try_from(bin.info.width).ok()?;
    let world_height = usize::try_from(bin.info.height).ok()?;
    if length == world_width.checked_mul(world_height)? {
        return Some(world);
    }

    let width = usize::try_from(btl.master.map_width).ok()?;
    let height = usize::try_from(btl.master.map_height).ok()?;
    if length < width.checked_mul(height)? {
        return None;
    }

    Some(grid_to_index(usize::try_from(grid.x).ok()?, usize::try_from(grid.y).ok()?, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wc4::bin::{BinInfo, Topography};
    use crate::wc4::btl_data::Master;

    const WIDTH: i32 = 4;

    fn bin(width: i32, height: i32, topographies: Vec<Topography>) -> Bin {
        Bin {
            info: BinInfo {
                width,
                height,
                ..default()
            },
            topographies,
            trailing: Vec::new(),
        }
    }

    fn btl(width: i32, height: i32) -> Btl {
        let count = usize::try_from(width * height).unwrap();

        Btl {
            master: Master {
                map_width: width,
                map_height: height,
                ..default()
            },
            province_vec: vec![0; count],
            belong_vec: vec![0; count],
            ..default()
        }
    }

    fn fixtures() -> (Btl, Bin) {
        let mut bin = bin(WIDTH, 4, vec![Topography::default(); 16]);
        bin.topographies[5] = Topography {
            r#type: 2,
            id: 3,
            ..default()
        };

        (btl(WIDTH, 4), bin)
    }

    #[test]
    fn summary_describes_the_selected_tile() {
        let (btl, bin) = fixtures();
        let summary = tile_summary(&btl, &bin, IVec2::new(1, 1)).unwrap();

        assert_eq!(summary.grid, IVec2::new(1, 1));
        assert_eq!(summary.map, IVec2::new(1, 1));
        assert!(!summary.water);
    }

    #[test]
    fn summary_uses_the_terrain_type_for_water() {
        let mut bin = bin(WIDTH, 4, vec![Topography::default(); 16]);
        bin.topographies[5] = Topography {
            r#type: 1,
            water: 0,
            ..default()
        };

        let summary = tile_summary(&btl(WIDTH, 4), &bin, IVec2::new(1, 1)).unwrap();

        assert!(summary.water);
    }

    #[test]
    fn summary_rejects_positions_outside_the_map() {
        let (btl, bin) = fixtures();

        assert!(tile_summary(&btl, &bin, IVec2::new(-1, 0)).is_none());
        assert!(tile_summary(&btl, &bin, IVec2::new(WIDTH, 0)).is_none());
    }

    #[test]
    fn every_named_field_round_trips() {
        let (mut btl, mut bin) = fixtures();
        let grid = IVec2::new(1, 1);

        for field in 0..tile_field_names().len() {
            assert!(
                tile_field_value(&btl, &bin, grid, field).is_some(),
                "field {field} is not readable"
            );
            assert!(
                set_tile_field(&mut btl, &mut bin, grid, field, 7),
                "field {field} is not writable"
            );
            assert_eq!(tile_field_value(&btl, &bin, grid, field), Some(7));
        }
    }

    #[test]
    fn set_tile_field_clamps_to_the_field_range() {
        let (mut btl, mut bin) = fixtures();
        let grid = IVec2::new(1, 1);

        assert!(set_tile_field(&mut btl, &mut bin, grid, 0, 999));
        assert_eq!(tile_field_value(&btl, &bin, grid, 0), Some(i32::from(u8::MAX)));

        assert!(set_tile_field(&mut btl, &mut bin, grid, 2, 999));
        assert_eq!(tile_field_value(&btl, &bin, grid, 2), Some(i32::from(i8::MAX)));
    }

    #[test]
    fn unknown_fields_and_positions_are_rejected() {
        let (mut btl, mut bin) = fixtures();

        assert_eq!(tile_field_value(&btl, &bin, IVec2::new(1, 1), tile_field_names().len()), None);
        assert!(!set_tile_field(&mut btl, &mut bin, IVec2::new(1, 1), tile_field_names().len(), 1));
        assert!(!set_tile_field(&mut btl, &mut bin, IVec2::new(9, 9), 0, 1));
    }

    #[test]
    fn province_and_belong_use_the_map_index_space() {
        let (mut btl, mut bin) = fixtures();
        let grid = IVec2::new(2, 1);

        assert!(set_tile_field(&mut btl, &mut bin, grid, 12, 42));
        assert!(set_tile_field(&mut btl, &mut bin, grid, 13, 5));
        assert_eq!(btl.province_vec[6], 42);
        assert_eq!(btl.belong_vec[6], 5);
    }

    #[test]
    fn capture_uses_world_terrain_and_each_tables_own_layout() {
        let mut btl = btl(2, 2);
        btl.master.map_capture_x = 3;
        btl.master.map_capture_y = 2;
        btl.province_vec = vec![0; 64];
        btl.belong_vec.extend([91, 92]);
        let mut bin = bin(8, 8, vec![Topography::default(); 64]);
        let grid = IVec2::new(1, 1);

        assert_eq!(tile_index(&btl, &bin, grid), Some(28));
        assert!(set_tile_field(&mut btl, &mut bin, grid, 1, 8));
        assert!(set_tile_field(&mut btl, &mut bin, grid, 12, -9));
        assert!(set_tile_field(&mut btl, &mut bin, grid, 13, 5));
        assert_eq!(bin.topographies[28].id, 8);
        assert_eq!(btl.province_vec[28], -9);
        assert_eq!(btl.province_vec[3], 0);
        assert_eq!(btl.belong_vec, [0, 0, 0, 5, 91, 92]);
        assert_eq!(province_at(&btl, &bin, grid), Some(-9));
        assert_eq!(belong_at(&btl, &bin, grid), Some(5));

        btl.province_vec = vec![0; 5];
        btl.belong_vec = vec![0; 64];
        assert!(set_tile_field(&mut btl, &mut bin, grid, 12, 11));
        assert!(set_tile_field(&mut btl, &mut bin, grid, 13, 12));
        assert_eq!(btl.province_vec, [0, 0, 0, 11, 0]);
        assert_eq!(btl.belong_vec[28], 12);
    }

    #[test]
    fn short_tables_only_disable_the_affected_field() {
        let (mut btl, mut bin) = fixtures();
        btl.province_vec.pop();
        assert!(!set_tile_field(&mut btl, &mut bin, IVec2::ZERO, 12, 7));
        assert_eq!(btl.province_vec[0], 0);
        assert!(set_tile_field(&mut btl, &mut bin, IVec2::ZERO, 13, 8));
        btl.province_vec.push(0);
        btl.belong_vec.pop();
        assert!(set_tile_field(&mut btl, &mut bin, IVec2::ZERO, 12, 9));
        assert!(!set_tile_field(&mut btl, &mut bin, IVec2::ZERO, 13, 10));
        assert_eq!(btl.belong_vec[0], 8);
    }

    #[test]
    fn invalid_capture_or_missing_terrain_blocks_all_tile_fields() {
        let (mut btl, mut bin) = fixtures();
        let grid = IVec2::new(1, 1);
        for offset in [-1, 1, i32::MAX] {
            btl.master.map_capture_x = offset;
            assert_eq!(tile_index(&btl, &bin, grid), None);
            assert!(!set_tile_field(&mut btl, &mut bin, grid, 12, 7));
        }
        btl.master.map_capture_x = 0;
        bin.topographies.truncate(5);
        for field in 0..tile_field_names().len() {
            assert_eq!(tile_field_value(&btl, &bin, grid, field), None);
            assert!(!set_tile_field(&mut btl, &mut bin, grid, field, 7));
        }
        assert_eq!(btl.province_vec[5], 0);
        assert_eq!(btl.belong_vec[5], 0);
    }

    #[test]
    fn province_arrays_in_world_space_use_the_world_index() {
        let mut btl = btl(2, 2);
        btl.province_vec = vec![0; 64];
        btl.belong_vec = vec![0; 64];
        let mut bin = bin(8, 8, vec![Topography::default(); 64]);

        assert!(set_tile_field(&mut btl, &mut bin, IVec2::new(1, 1), 12, 9));
        assert_eq!(btl.province_vec[9], 9);
        assert_eq!(tile_field_value(&btl, &bin, IVec2::new(1, 1), 12), Some(9));
    }
}
