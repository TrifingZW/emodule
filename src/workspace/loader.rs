//! 场景准备与保存。

use std::{io, sync::Arc};

use super::{
    catalog::{MapCatalog, MapEntry, StageEntry},
    error::{SaveStatus, WorkspaceError, WriteStatus},
    layout::{AtomicReplace, Workspace},
    rel_path::RelPath,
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
    let (stage_bytes, stage_metadata) = workspace.read_target(&entry.path)?;

    let btl = Btl::parse(&stage_bytes)
        .map_err(|error| WorkspaceError::at(&stage_path, error.to_string()))?;
    let btl_saveable = btl.saveable(&stage_bytes);
    let btl_stamp = FileStamp::loaded(&stage_metadata, stage_bytes);
    let map = maps.resolve(btl.master.map_index).map_err(|error| error.with_path(&stage_path))?;
    let embedded_terrain = btl.master.map_index == 0;

    let (bin, bin_saveable, bin_stamp) = if embedded_terrain {
        (embedded_bin(&btl, &stage_path)?, btl_saveable, btl_stamp.polling_copy())
    } else {
        let map_path = workspace.resolve(&map.file);
        let (map_bytes, map_metadata) = workspace.read_target(&map.file)?;
        let bin = Bin::parse(&map_bytes)
            .map_err(|error| WorkspaceError::at(&map_path, error.to_string()))?;
        let bin_saveable = bin.saveable(&map_bytes);

        (bin, bin_saveable, FileStamp::loaded(&map_metadata, map_bytes))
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
        history: Default::default(),
        btl_stamp: prepared.btl_stamp,
        bin_stamp: prepared.bin_stamp,
        edit_revision: 0,
        save_feedback: None,
    }
}

/// 每个计划项只借用一个物理文件的状态；内嵌地形没有独立的 BIN 项。
struct SaveTarget<'a> {
    path: &'a RelPath,
    data: Payload<'a>,
    saveable: bool,
    stamp: &'a mut FileStamp,
    status: SaveStatus,
}

enum Payload<'a> {
    Btl(&'a Btl),
    Bin(&'a Bin),
}

impl SaveTarget<'_> {
    /// 只接受基线或本进程确实替换过的输出。即使第三种内容恰好等于新的编辑，
    /// 也不能把第三方写入认作已确认的保存点。
    fn prepare(&mut self, workspace: &Workspace) -> Result<Option<Arc<Vec<u8>>>, WorkspaceError> {
        if !self.saveable {
            return Err(WorkspaceError::new("文件不能无损写回，已禁止保存"));
        }
        // 先核实上次替换。即使本次编码或预留失败，也不能退回旧保存点。
        let (disk, metadata) = workspace.read_target(self.path)?;
        self.status.previous_verified =
            self.stamp.confirm_output(&disk, &metadata).map_err(stamp_error)?;
        if !self.status.previous_verified
            && !self.stamp.confirm_baseline(&disk, &metadata).map_err(stamp_error)?
        {
            return Err(conflict());
        }
        if !self.stamp.dirty() {
            self.status.current = WriteStatus::Unchanged;
            return Ok(None);
        }
        self.status.current = WriteStatus::NotWritten;
        let encoded = match self.data {
            Payload::Btl(btl) => btl.encode(),
            Payload::Bin(bin) => bin.encode(),
        }
        .map_err(|error| WorkspaceError::new(format!("编码失败: {error}")))?;
        // 本轮仅支持固定宽度字段编辑，不允许损坏的记录数或未知尾部改变文件长度。
        if encoded.len() != self.stamp.baseline.len() {
            return Err(WorkspaceError::new("编码长度与原件不同，不支持改变文件布局"));
        }
        Ok(Some(Arc::new(encoded)))
    }

    fn replace(
        &mut self,
        workspace: &Workspace,
        file: AtomicReplace<'_>,
        bytes: Arc<Vec<u8>>,
        checkpoint: &mut impl FnMut(&RelPath, SaveStep) -> Result<(), WorkspaceError>,
    ) -> Result<(), WorkspaceError> {
        file.write_atomic(&bytes, || {
            checkpoint(self.path, SaveStep::Replace)?;
            let (disk, metadata) = workspace.read_target(self.path)?;
            if metadata.permissions().readonly() {
                return Err(WorkspaceError::new("文件为只读"));
            }
            if disk.as_slice() != self.stamp.baseline.as_slice() {
                return Err(conflict());
            }
            Ok(())
        })?;

        // rename 与取戳是两个不同的提交点。以下任一步失败，都要留下本次输出。
        self.stamp.replaced(bytes);
        self.status.current = WriteStatus::Unverified;
        let (disk, metadata) = workspace.read_target(self.path)?;
        checkpoint(self.path, SaveStep::ReadBack)?;
        if !self.stamp.confirm_output(&disk, &metadata).map_err(stamp_error)? {
            return Err(WorkspaceError::new("替换后读取的文件不再是本次输出，请核实外部修改"));
        }
        self.status.current = WriteStatus::Written;
        Ok(())
    }
}

fn stamp_error(error: io::Error) -> WorkspaceError {
    WorkspaceError::new(format!("无法取得修改时间: {error}"))
}

fn conflict() -> WorkspaceError {
    WorkspaceError::new("内容冲突：文件已被其他程序修改，未覆盖外部版本")
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SaveStep {
    Replace,
    ReadBack,
}

/// 先预检、预编码全部目标，再预留全部同目录临时文件，最后逐文件替换。
fn save_targets(
    workspace: &Workspace,
    targets: &mut [SaveTarget<'_>],
    mut checkpoint: impl FnMut(&RelPath, SaveStep) -> Result<(), WorkspaceError>,
) -> Result<(), (usize, WorkspaceError)> {
    let mut outputs = Vec::new();
    for (index, target) in targets.iter_mut().enumerate() {
        if let Some(bytes) = target.prepare(workspace).map_err(|error| (index, error))? {
            outputs.push((index, bytes));
        }
    }
    let mut replacements = Vec::new();
    for (index, bytes) in outputs {
        let file =
            workspace.reserve_replace(targets[index].path).map_err(|error| (index, error))?;
        replacements.push((index, file, bytes));
    }
    for (index, file, bytes) in replacements {
        targets[index]
            .replace(workspace, file, bytes, &mut checkpoint)
            .map_err(|error| (index, error))?;
    }
    Ok(())
}

/// 保存只对单个物理文件提供原子替换，不回滚已经完成的目标。
pub(crate) fn save_document(
    workspace: &Workspace,
    document: &mut StageDocument,
) -> Result<(), WorkspaceError> {
    save_with(workspace, document, |_, _| Ok(()))
}

fn save_with(
    workspace: &Workspace,
    document: &mut StageDocument,
    checkpoint: impl FnMut(&RelPath, SaveStep) -> Result<(), WorkspaceError>,
) -> Result<(), WorkspaceError> {
    let btl_dirty = document.btl_dirty();
    let bin_dirty = document.bin_dirty();
    if !btl_dirty && !bin_dirty {
        document.save_feedback = None;
        return Ok(());
    }

    let mut targets = Vec::new();
    if btl_dirty {
        if document.embedded_terrain {
            document.btl.terrain_vec.clone_from(&document.bin.topographies);
        }
        let status = initial_status(&document.btl_stamp);
        targets.push(SaveTarget {
            path: &document.stage.path,
            data: Payload::Btl(&document.btl),
            saveable: document.btl_saveable,
            stamp: &mut document.btl_stamp,
            status,
        });
    }
    if bin_dirty {
        let status = initial_status(&document.bin_stamp);
        targets.push(SaveTarget {
            path: &document.map.file,
            data: Payload::Bin(&document.bin),
            saveable: document.bin_saveable,
            stamp: &mut document.bin_stamp,
            status,
        });
    }
    let result = save_targets(workspace, &mut targets, checkpoint).map_err(|(index, cause)| {
        WorkspaceError::save(
            targets.iter().map(|target| (target.path, target.status)),
            index,
            cause,
        )
    });
    if document.embedded_terrain {
        document.bin_stamp = document.btl_stamp.polling_copy();
    }
    document.save_feedback = result.as_ref().err().map(ToString::to_string);
    result
}

fn initial_status(stamp: &FileStamp) -> SaveStatus {
    SaveStatus {
        previous_verified: false,
        current: if stamp.has_unverified() {
            WriteStatus::Unverified
        } else {
            WriteStatus::NotWritten
        },
    }
}

/// 工作区测试按字段定义写入，避免另造标脏路径。
#[cfg(test)]
pub(super) fn edit_tile(
    document: &mut StageDocument,
    grid: bevy::prelude::IVec2,
    name: &str,
    value: i32,
) -> crate::wc4::edit::Change {
    use crate::wc4::{edit, tile_field_names};

    let field = tile_field_names().iter().position(|&label| label == name).unwrap();
    let target = edit::Target::Tile {
        grid,
        field,
    };
    let change = edit::plan(document, document.epoch, target, value).unwrap().unwrap();
    edit::apply(document, change).unwrap();
    document.record_change(change);
    change
}

#[cfg(test)]
#[path = "loader_save_tests.rs"]
mod save_tests;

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
        let mut bin = Bin {
            info: BinInfo {
                width: 2,
                height: 2,
                ..default()
            },
            topographies: vec![Default::default(); 4],
            trailing: Vec::new(),
        };
        bin.topographies[0].water = 1;
        fs::write(stage_dir.join("test.btl"), btl.encode().unwrap()).unwrap();
        fs::write(root.join("assets/world.bin"), bin.encode().unwrap()).unwrap();

        let workspace = Workspace::open(&root).unwrap();
        let catalog = super::super::catalog::scan(&workspace).unwrap();
        let (maps, _) = super::super::catalog::load_maps(&workspace);
        let prepared = prepare_stage(&workspace, &catalog.stages[0], &maps, 1).unwrap();
        let mut document = commit_stage(prepared);

        edit_tile(&mut document, IVec2::ZERO, "Province", 42);
        edit_tile(&mut document, IVec2::ZERO, "Terrain Id", 3);
        save_document(&workspace, &mut document).unwrap();

        let saved = Btl::parse(&fs::read(stage_dir.join("test.btl")).unwrap()).unwrap();
        let saved_bin = Bin::parse(&fs::read(root.join("assets/world.bin")).unwrap()).unwrap();
        assert_eq!(saved.province_vec[0], 42);
        assert_eq!(saved_bin.topographies[0].id, 3);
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
        let world_path = root.join("assets/world.bin");
        fs::write(&world_path, world.encode().unwrap()).unwrap();

        let workspace = Workspace::open(&root).unwrap();
        fs::remove_file(&world_path).unwrap();
        let catalog = super::super::catalog::scan(&workspace).unwrap();
        let (maps, _) = super::super::catalog::load_maps(&workspace);
        let prepared = prepare_stage(&workspace, &catalog.stages[0], &maps, 1).unwrap();
        let mut document = commit_stage(prepared);

        assert!(document.embedded_terrain);
        edit_tile(&mut document, IVec2::X, "Terrain", 2);
        assert!(document.btl_dirty());
        assert!(!document.bin_dirty());
        assert!(document.shared_terrain_notice().is_none());
        assert_eq!(document.edit_revision(), 1);
        let result = save_with(&workspace, &mut document, |path, step| {
            assert_eq!(path.display(), "stage/local.btl");
            if step == SaveStep::ReadBack {
                return Err(WorkspaceError::new("注入取戳失败"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(document.btl_dirty());
        assert!(!document.bin_stamp.dirty());
        assert!(Arc::ptr_eq(&document.btl_stamp.baseline, &document.bin_stamp.baseline));
        save_with(&workspace, &mut document, |_, _| panic!("内嵌地形不应重复替换")).unwrap();
        assert!(Arc::ptr_eq(&document.btl_stamp.baseline, &document.bin_stamp.baseline));
        assert_eq!(document.btl_stamp.modified, document.bin_stamp.modified);
        assert_eq!(document.edit_revision(), 1);
        assert!(!world_path.exists());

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
