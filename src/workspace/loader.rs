//! 场景准备与保存。

use std::fs;

use super::{
    catalog::{MapCatalog, MapEntry, StageEntry},
    error::WorkspaceError,
    layout::Workspace,
};
use crate::wc4::{
    bin::{Bin, BinInfo},
    btl::Btl,
    document::{FileStamp, StageDocument},
};

/// 已校验、等待提交的场景。
pub(crate) struct PreparedStage {
    /// Stage 代际。
    pub(crate) epoch: u64,
    /// 场景目录项。
    pub(crate) stage: StageEntry,
    /// 地图。
    pub(crate) map: MapEntry,
    /// 场景数据。
    pub(crate) btl: Btl,
    /// 世界地形。
    pub(crate) bin: Bin,
    /// 地形是否内嵌在场景文件中。
    pub(crate) embedded_terrain: bool,
    /// 场景是否可保存。
    pub(crate) btl_saveable: bool,
    /// 地图是否可保存。
    pub(crate) bin_saveable: bool,
    /// 场景文件状态。
    pub(crate) btl_stamp: FileStamp,
    /// 地图文件状态。
    pub(crate) bin_stamp: FileStamp,
}

/// 读取、解析并校验一个场景。
pub(crate) fn prepare_stage(
    workspace: &Workspace,
    entry: &StageEntry,
    maps: &MapCatalog,
    epoch: u64,
) -> Result<PreparedStage, WorkspaceError> {
    let stage_path = workspace.resolve(&entry.path);
    let stage_metadata = fs::metadata(&stage_path)
        .map_err(|error| WorkspaceError::at(&stage_path, error.to_string()))?;
    let stage_bytes = workspace.read(&entry.path)?;

    let btl = Btl::parse(&stage_bytes)
        .map_err(|error| WorkspaceError::at(&stage_path, error.to_string()))?;
    let btl_saveable = btl.saveable(&stage_bytes);
    let btl_stamp = FileStamp::from_metadata(&stage_metadata);
    let map = maps.resolve(btl.master.map_index).map_err(|error| error.with_path(&stage_path))?;
    let embedded_terrain = btl.master.map_index == 0;

    let (bin, bin_saveable, bin_stamp) = if embedded_terrain {
        (embedded_bin(&btl, &stage_path)?, btl_saveable, btl_stamp.clone())
    } else {
        let map_path = workspace.resolve(&map.file);
        let map_metadata = fs::metadata(&map_path)
            .map_err(|error| WorkspaceError::at(&map_path, error.to_string()))?;
        let map_bytes = workspace.read(&map.file)?;
        let bin = Bin::parse(&map_bytes)
            .map_err(|error| WorkspaceError::at(&map_path, error.to_string()))?;
        let bin_saveable = bin.saveable(&map_bytes);

        (bin, bin_saveable, FileStamp::from_metadata(&map_metadata))
    };

    validate_extent(&btl, &bin, &stage_path)?;
    validate_coordinates(&btl, &bin, &stage_path)?;

    Ok(PreparedStage {
        epoch,
        stage: entry.clone(),
        map,
        btl,
        bin,
        embedded_terrain,
        btl_saveable,
        bin_saveable,
        btl_stamp,
        bin_stamp,
    })
}

/// 用场景内嵌地形构建地形视图。
///
/// 地图序号为 0 的场景把地形保存在 `.btl` 内部，地图文件仅用于世界级场景。
fn embedded_bin(btl: &Btl, stage_path: &std::path::Path) -> Result<Bin, WorkspaceError> {
    let area = usize::try_from(btl.master.map_width)
        .ok()
        .zip(usize::try_from(btl.master.map_height).ok())
        .and_then(|(width, height)| width.checked_mul(height))
        .ok_or_else(|| WorkspaceError::at(stage_path, "场景地图尺寸溢出"))?;

    if btl.terrain_vec.len() != area {
        return Err(WorkspaceError::at(
            stage_path,
            format!("场景内嵌地形数量 {} 与地图尺寸 {area} 不一致", btl.terrain_vec.len()),
        ));
    }

    Ok(Bin {
        info: BinInfo {
            width: btl.master.map_width,
            height: btl.master.map_height,
            ..BinInfo::default()
        },
        topographies: btl.terrain_vec.clone(),
        trailing: Vec::new(),
    })
}

/// 校验场景矩形位于世界地形内。
fn validate_extent(
    btl: &Btl,
    bin: &Bin,
    stage_path: &std::path::Path,
) -> Result<(), WorkspaceError> {
    let master = &btl.master;

    if master.map_width <= 0 || master.map_height <= 0 {
        return Err(WorkspaceError::at(stage_path, "场景地图尺寸必须为正数"));
    }

    if master.map_index < 0 {
        return Err(WorkspaceError::at(stage_path, "场景地图序号不能为负"));
    }

    let right = master
        .map_capture_x
        .checked_add(master.map_width)
        .ok_or_else(|| WorkspaceError::at(stage_path, "场景地图宽度溢出"))?;
    let bottom = master
        .map_capture_y
        .checked_add(master.map_height)
        .ok_or_else(|| WorkspaceError::at(stage_path, "场景地图高度溢出"))?;

    if master.map_capture_x < 0
        || master.map_capture_y < 0
        || right > bin.info.width
        || bottom > bin.info.height
    {
        return Err(WorkspaceError::at(
            stage_path,
            format!(
                "场景范围 {}×{} @ ({}, {}) 超出世界 {}×{}",
                master.map_width,
                master.map_height,
                master.map_capture_x,
                master.map_capture_y,
                bin.info.width,
                bin.info.height
            ),
        ));
    }

    Ok(())
}

/// 校验城市与军队坐标落在场景矩形内。
///
/// 旧版或未识别的布局即使总长度吻合，也会让城市、军队等数组错位；
/// 在此拒绝加载，避免编辑器把后续编辑写回错误位置。
fn validate_coordinates(
    btl: &Btl,
    bin: &Bin,
    stage_path: &std::path::Path,
) -> Result<(), WorkspaceError> {
    let master = &btl.master;
    let width = bin.info.width;

    if width <= 0 || bin.info.height <= 0 {
        return Err(WorkspaceError::at(stage_path, "地形尺寸必须为正数"));
    }

    let in_scene = |index: i32| {
        if index < 0 {
            return false;
        }

        let grid_x = index % width - master.map_capture_x;
        let grid_y = index / width - master.map_capture_y;

        (0..master.map_width).contains(&grid_x) && (0..master.map_height).contains(&grid_y)
    };

    if let Some(city) = btl.city_vec.iter().find(|city| !in_scene(i32::from(city.coordinate))) {
        return Err(WorkspaceError::at(
            stage_path,
            format!("城市坐标越过场景范围: {}", city.coordinate),
        ));
    }

    if let Some(army) = btl.army_vec.iter().find(|army| {
        let coordinate = i32::from(army.coordinate);

        coordinate != -1 && !in_scene(coordinate)
    }) {
        return Err(WorkspaceError::at(
            stage_path,
            format!("军队坐标越过场景范围: {}", army.coordinate),
        ));
    }

    Ok(())
}

/// 将 PreparedStage 提交为当前文档。
pub(crate) fn commit_stage(prepared: PreparedStage) -> StageDocument {
    StageDocument {
        epoch: prepared.epoch,
        stage: prepared.stage,
        map: prepared.map,
        btl: prepared.btl,
        bin: prepared.bin,
        embedded_terrain: prepared.embedded_terrain,
        btl_saveable: prepared.btl_saveable,
        bin_saveable: prepared.bin_saveable,
        btl_dirty: false,
        bin_dirty: false,
        btl_stamp: prepared.btl_stamp,
        bin_stamp: prepared.bin_stamp,
    }
}

/// 保存当前场景文档。
pub(crate) fn save_document(
    workspace: &Workspace,
    document: &mut StageDocument,
) -> Result<(), WorkspaceError> {
    // 1) 内嵌地形与场景数据同文件，写回前先合并地形修改。
    if document.embedded_terrain && (document.btl_dirty || document.bin_dirty) {
        document.btl.terrain_vec = document.bin.topographies.clone();
        document.btl_dirty = true;
        document.bin_dirty = false;
    }

    // 2) 在写入任何文件前完成全部可写性与外部修改检查，避免只成功保存一半。
    if document.btl_dirty {
        if !document.btl_saveable {
            return Err(WorkspaceError::at(
                workspace.resolve(document.btl_path()),
                "场景文件包含编辑器未识别的数据，已禁止保存",
            ));
        }
        ensure_unchanged(workspace, document.btl_path(), &document.btl_stamp)?;
    }
    if document.bin_dirty {
        if !document.bin_saveable {
            return Err(WorkspaceError::at(
                workspace.resolve(document.bin_path()),
                "地图文件包含编辑器未识别的数据，已禁止保存",
            ));
        }
        ensure_unchanged(workspace, document.bin_path(), &document.bin_stamp)?;
    }

    // 3) 先编码，编码失败时不产生任何写入。
    let btl_bytes = if document.btl_dirty {
        Some(document.btl.encode().map_err(|error| {
            WorkspaceError::at(workspace.resolve(document.btl_path()), error.to_string())
        })?)
    } else {
        None
    };
    let bin_bytes = if document.bin_dirty {
        Some(document.bin.encode().map_err(|error| {
            WorkspaceError::at(workspace.resolve(document.bin_path()), error.to_string())
        })?)
    } else {
        None
    };

    // 4) 逐文件原子写入；成功后立即更新对应状态。
    if let Some(bytes) = btl_bytes {
        workspace.write_atomic(document.btl_path(), &bytes)?;
        let new_stamp = stamp(workspace, document.btl_path())?;
        document.btl_dirty = false;
        document.btl_stamp = new_stamp;
    }

    if let Some(bytes) = bin_bytes {
        workspace.write_atomic(document.bin_path(), &bytes)?;
        let new_stamp = stamp(workspace, document.bin_path())?;
        document.bin_dirty = false;
        document.bin_stamp = new_stamp;
    }

    Ok(())
}

/// 检查文件在加载后未被外部修改。
fn ensure_unchanged(
    workspace: &Workspace,
    path: &super::rel_path::RelPath,
    stamp: &FileStamp,
) -> Result<(), WorkspaceError> {
    let full = workspace.resolve(path);
    let metadata =
        fs::metadata(&full).map_err(|error| WorkspaceError::at(&full, error.to_string()))?;

    if !stamp.matches(&metadata) {
        return Err(WorkspaceError::at(full, "文件已被其他程序修改，请重新加载后再保存"));
    }

    Ok(())
}

/// 读取新的文件状态。
fn stamp(
    workspace: &Workspace,
    path: &super::rel_path::RelPath,
) -> Result<FileStamp, WorkspaceError> {
    let full = workspace.resolve(path);
    let metadata =
        fs::metadata(&full).map_err(|error| WorkspaceError::at(&full, error.to_string()))?;

    Ok(FileStamp::from_metadata(&metadata))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bevy::prelude::*;

    use super::*;
    use crate::wc4::{
        bin::{BinInfo, Topography},
        btl_data::{City, Master},
    };

    #[test]
    fn save_writes_modified_values() {
        let root = std::env::temp_dir().join(format!("emodule-save-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let stage_dir = root.join("assets/stage");
        fs::create_dir_all(&stage_dir).unwrap();

        let btl = Btl {
            master: Master {
                map_index: 1,
                map_width: 2,
                map_height: 2,
                total_tiles: 4,
                ..default()
            },
            province_vec: vec![0; 4],
            belong_vec: vec![0; 4],
            ..default()
        };
        let bin = Bin {
            info: BinInfo {
                width: 2,
                height: 2,
                ..default()
            },
            topographies: vec![Default::default(); 4],
            trailing: Vec::new(),
        };
        fs::write(stage_dir.join("test.btl"), btl.encode().unwrap()).unwrap();
        fs::write(root.join("assets/world.bin"), bin.encode().unwrap()).unwrap();

        let workspace = Workspace::open(&root).unwrap();
        let catalog = super::super::catalog::scan(&workspace).unwrap();
        let (maps, _) = super::super::catalog::load_maps(&workspace);
        let prepared = prepare_stage(&workspace, &catalog.stages[0], &maps, 1).unwrap();
        let mut document = commit_stage(prepared);

        document.btl.province_vec[0] = 42;
        document.bin.topographies[0].water = 1;
        document.mark_btl_dirty();
        document.mark_bin_dirty();
        save_document(&workspace, &mut document).unwrap();

        let saved = Btl::parse(&fs::read(stage_dir.join("test.btl")).unwrap()).unwrap();
        let saved_bin = Bin::parse(&fs::read(root.join("assets/world.bin")).unwrap()).unwrap();
        assert_eq!(saved.province_vec[0], 42);
        assert_eq!(saved_bin.topographies[0].water, 1);
        assert!(!document.dirty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn embedded_terrain_is_saved_into_the_stage() {
        let root =
            std::env::temp_dir().join(format!("emodule-embedded-save-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let stage_dir = root.join("assets/stage");
        fs::create_dir_all(&stage_dir).unwrap();

        let btl = Btl {
            master: Master {
                map_index: 0,
                map_width: 2,
                map_height: 2,
                total_tiles: 4,
                ..default()
            },
            terrain_vec: vec![Topography::default(); 4],
            province_vec: vec![0; 4],
            belong_vec: vec![0; 4],
            ..default()
        };
        let world = Bin {
            info: BinInfo {
                width: 2,
                height: 2,
                ..default()
            },
            topographies: vec![Topography::default(); 4],
            trailing: Vec::new(),
        };
        fs::write(stage_dir.join("local.btl"), btl.encode().unwrap()).unwrap();
        fs::write(root.join("assets/world.bin"), world.encode().unwrap()).unwrap();

        let workspace = Workspace::open(&root).unwrap();
        let catalog = super::super::catalog::scan(&workspace).unwrap();
        let (maps, _) = super::super::catalog::load_maps(&workspace);
        let prepared = prepare_stage(&workspace, &catalog.stages[0], &maps, 1).unwrap();
        let mut document = commit_stage(prepared);

        assert!(document.embedded_terrain);
        document.bin.topographies[1].r#type = 2;
        document.mark_bin_dirty();
        assert!(document.btl_dirty);
        assert!(!document.bin_dirty);
        save_document(&workspace, &mut document).unwrap();

        let saved = Btl::parse(&fs::read(stage_dir.join("local.btl")).unwrap()).unwrap();
        assert_eq!(saved.terrain_vec[1].r#type, 2);
        assert_eq!(saved.province_vec, document.btl.province_vec);
        assert!(!document.dirty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn validate_coordinates_rejects_misaligned_cities() {
        let mut btl = Btl {
            master: Master {
                map_width: 2,
                map_height: 2,
                ..default()
            },
            city_vec: vec![City {
                coordinate: 4,
                ..default()
            }],
            ..default()
        };
        let bin = Bin {
            info: BinInfo {
                width: 2,
                height: 2,
                ..default()
            },
            topographies: vec![Topography::default(); 4],
            trailing: Vec::new(),
        };
        let path = std::path::Path::new("stage/local.btl");

        assert!(validate_coordinates(&btl, &bin, path).is_err());
        btl.city_vec[0].coordinate = 3;
        assert!(validate_coordinates(&btl, &bin, path).is_ok());
    }

    #[test]
    fn sample_workspace_stages_parse_when_configured() {
        let Ok(root) = std::env::var("EMODULE_SAMPLE_WORKSPACE") else {
            return;
        };
        let workspace = Workspace::open(std::path::Path::new(&root)).unwrap();
        let catalog = super::super::catalog::scan(&workspace).unwrap();
        let (maps, warnings) = super::super::catalog::load_maps(&workspace);
        eprintln!("maps warnings: {warnings:?}");

        let mut failures = Vec::new();
        let mut unsaveable = Vec::new();
        for entry in &catalog.stages {
            match prepare_stage(&workspace, entry, &maps, 0) {
                Ok(prepared) => {
                    if !prepared.btl_saveable || !prepared.bin_saveable {
                        unsaveable.push(format!(
                            "{}: btl={} bin={}",
                            entry.path, prepared.btl_saveable, prepared.bin_saveable
                        ));
                    }
                }
                Err(error) => failures.push(format!("{}: {error}", entry.path)),
            }
        }

        eprintln!(
            "stages={} failures={} unsaveable={}",
            catalog.stages.len(),
            failures.len(),
            unsaveable.len()
        );
        for failure in failures.iter().take(50) {
            eprintln!("  {failure}");
        }
        for entry in unsaveable.iter().take(20) {
            eprintln!("  unsaveable {entry}");
        }
    }
}
