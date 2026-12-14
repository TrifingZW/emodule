//! 分文件保存与进程内重试。所有样本均为临时目录中的自制数据。

use std::{
    fs::{self, File},
    io::ErrorKind,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use bevy::prelude::IVec2;

use super::*;
use crate::{
    wc4::{
        btl_data::Master,
        edit::{self, Change},
    },
    workspace::catalog,
};

const STAGE: &str = "stage/test.btl";
const MAP: &str = "maps/Shared.BIN";

struct Fixture {
    root: PathBuf,
    workspace: Workspace,
    document: StageDocument,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("emodule-a2-{}-{serial}", std::process::id()));
            match fs::create_dir(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        };
        let assets = root.join("assets");
        for dir in ["config", "stage", "maps"] {
            fs::create_dir_all(assets.join(dir)).unwrap();
        }
        let btl = Btl {
            master: Master {
                map_index: 1,
                map_width: 1,
                map_height: 1,
                total_tiles: 1,
                ..Default::default()
            },
            province_vec: vec![0],
            belong_vec: vec![0],
            trailing: vec![0xaa],
            ..Default::default()
        };
        let bin = Bin {
            info: BinInfo {
                width: 1,
                height: 1,
                ..Default::default()
            },
            topographies: vec![Default::default()],
            trailing: vec![0xbb],
        };
        fs::write(assets.join(STAGE), btl.encode().unwrap()).unwrap();
        fs::write(assets.join(MAP), bin.encode().unwrap()).unwrap();
        let workspace = Workspace::open(&root).unwrap();
        let stages = catalog::scan(&workspace).unwrap();
        let mut maps = MapCatalog::default();
        maps.maps.insert(
            1,
            MapEntry {
                id: 1,
                name: "shared".into(),
                file: RelPath::parse(MAP).unwrap(),
                pixel_width: 0,
                pixel_height: 0,
            },
        );
        let document =
            commit_stage(prepare_stage(&workspace, &stages.stages[0], &maps, 1).unwrap());
        Self {
            root,
            workspace,
            document,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.workspace.assets_root.join(name)
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap()
    }

    fn stage_edit(&mut self, value: i16) {
        edit_tile(&mut self.document, IVec2::ZERO, "Province", i32::from(value));
    }

    fn map_edit(&mut self, value: u8) {
        edit_tile(&mut self.document, IVec2::ZERO, "Terrain Id", i32::from(value));
    }

    fn attempt(
        &mut self,
        checkpoint: impl FnMut(&RelPath, SaveStep) -> Result<(), WorkspaceError>,
    ) -> Result<(), WorkspaceError> {
        let result = save_with(&self.workspace, &mut self.document, checkpoint);
        let feedback = result.as_ref().err().map(ToString::to_string);
        assert_eq!(self.document.save_feedback(), feedback.as_deref());
        result
    }

    fn fail(&mut self, name: &str, step: SaveStep) -> String {
        self.attempt(|path, at| {
            if path.display() == name && step == at {
                Err(WorkspaceError::new("注入 I/O 失败"))
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .to_string()
    }

    fn save_and_count_replacements(&mut self) -> Vec<String> {
        let mut writes = Vec::new();
        self.attempt(|path, at| {
            if at == SaveStep::Replace {
                writes.push(path.display());
            }
            Ok(())
        })
        .unwrap();
        writes
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn second_replace_failure_leaves_only_the_map_to_retry() {
    let mut f = Fixture::new();
    let original_map = f.read(MAP);
    f.stage_edit(42);
    f.map_edit(2);
    let error = f.fail(MAP, SaveStep::Replace);
    assert!(error.contains("stage/test.btl：已写"), "{error}");
    assert!(error.contains("maps/Shared.BIN：未写"), "{error}");
    assert!(!f.document.btl_dirty() && f.document.bin_dirty());
    assert_eq!(Btl::parse(&f.read(STAGE)).unwrap().province_vec, [42]);
    assert_eq!(f.read(MAP), original_map);

    // 连读取都不应依赖已确认的文件。
    fs::remove_file(f.path(STAGE)).unwrap();
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(Bin::parse(&f.read(MAP)).unwrap().topographies[0].id, 2);
    assert!(!f.document.dirty());
    fs::remove_file(f.path(MAP)).unwrap();
    assert!(f.save_and_count_replacements().is_empty());
    assert_eq!(f.document.edit_revision(), 2);
}

#[test]
fn stage_only_save_does_not_require_the_map() {
    let mut f = Fixture::new();
    f.stage_edit(7);
    fs::remove_file(f.path(MAP)).unwrap();
    assert_eq!(f.save_and_count_replacements(), [STAGE]);
    assert_eq!(Btl::parse(&f.read(STAGE)).unwrap().province_vec, [7]);
    assert!(!f.path(MAP).exists());
}

#[test]
fn map_encoding_or_permission_failure_leaves_both_originals_intact() {
    let mut f = Fixture::new();
    let originals = (f.read(STAGE), f.read(MAP));
    f.stage_edit(7);
    f.map_edit(1);
    let tile = f.document.bin.topographies.pop().unwrap();
    let error = f.attempt(|_, _| panic!("unexpected replacement")).unwrap_err().to_string();
    assert!(error.contains("编码长度"));
    assert!(error.contains("stage/test.btl：未写"));
    assert!(error.contains("maps/Shared.BIN：未写"));
    assert_eq!((f.read(STAGE), f.read(MAP)), originals);
    f.document.bin.topographies.push(tile);

    let path = f.path(MAP);
    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let error = f.attempt(|_, _| panic!("unexpected replacement")).unwrap_err();
    fs::set_permissions(&path, permissions).unwrap();
    assert!(error.to_string().contains("只读"));
    assert!(f.document.btl_dirty() && f.document.bin_dirty());
    assert_eq!((f.read(STAGE), f.read(MAP)), originals);
}

#[test]
fn equal_length_and_mtime_do_not_hide_a_conflict_in_the_second_target() {
    let mut f = Fixture::new();
    let original_stage = f.read(STAGE);
    f.stage_edit(8);
    f.map_edit(1);
    let path = f.path(MAP);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut external = f.read(MAP);
    *external.last_mut().unwrap() ^= 1;
    fs::write(&path, &external).unwrap();
    File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    assert!(f.document.bin_stamp.matches(&fs::metadata(&path).unwrap()));

    let error = f.attempt(|_, _| panic!("unexpected replacement")).unwrap_err().to_string();
    assert!(error.contains("内容冲突"));
    assert!(error.contains("stage/test.btl：未写"));
    assert!(error.contains("maps/Shared.BIN：未写"));
    assert_eq!(f.read(STAGE), original_stage);
    assert_eq!(f.read(MAP), external);
    assert!(f.document.btl_dirty() && f.document.bin_dirty());
}

#[test]
fn change_after_preflight_is_checked_again_immediately_before_rename() {
    let mut f = Fixture::new();
    f.stage_edit(8);
    f.map_edit(1);
    let path = f.path(MAP);
    let external = b"external update";
    let error = f
        .attempt(|target, step| {
            if target.display() == MAP && step == SaveStep::Replace {
                fs::write(&path, external).unwrap();
            }
            Ok(())
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("内容冲突"));
    assert!(error.contains("stage/test.btl：已写"));
    assert!(error.contains("maps/Shared.BIN：未写"));
    assert!(!f.document.btl_dirty() && f.document.bin_dirty());
    assert_eq!(f.read(MAP), external);
}

#[test]
fn retry_verifies_matching_output_without_replacing_it_again() {
    let mut f = Fixture::new();
    f.stage_edit(8);
    f.map_edit(1);
    let error = f.fail(STAGE, SaveStep::ReadBack);
    assert!(error.contains("stage/test.btl：已替换，待核实"));
    assert!(error.contains("maps/Shared.BIN：未写"));
    assert!(f.document.btl_dirty() && f.document.bin_dirty());
    assert_eq!(Btl::parse(&f.read(STAGE)).unwrap().province_vec, [8]);
    f.map_edit(2);
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert!(!f.document.dirty());
    assert_eq!(f.document.edit_revision(), 3);
}

#[test]
fn retry_writes_if_unverified_target_is_back_at_the_baseline() {
    let mut f = Fixture::new();
    let original = f.read(MAP);
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    fs::write(f.path(MAP), original).unwrap();
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(Bin::parse(&f.read(MAP)).unwrap().topographies[0].id, 1);
    assert!(!f.document.dirty());
}

#[test]
fn confirming_an_older_output_does_not_clear_a_newer_edit() {
    let mut f = Fixture::new();
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    f.map_edit(2);
    let error = f.fail(MAP, SaveStep::Replace);
    assert!(error.contains("maps/Shared.BIN：未写"));
    assert!(error.contains("上次输出已核实"));
    assert!(f.document.bin_dirty());
    assert_eq!(Bin::parse(&f.read(MAP)).unwrap().topographies[0].id, 1);
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(Bin::parse(&f.read(MAP)).unwrap().topographies[0].id, 2);
    assert_eq!(f.document.edit_revision(), 2);
    assert!(!f.document.dirty());
}

#[test]
fn third_version_during_recovery_is_never_accepted_as_our_write() {
    let mut f = Fixture::new();
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    let replaced = f.read(MAP);
    f.map_edit(3);
    // 即使第三方内容碰巧等于最新编辑，也不是上一次发出的字节。
    let external = f.document.bin.encode().unwrap();
    fs::write(f.path(MAP), &external).unwrap();
    let error = f.attempt(|_, _| panic!("unexpected replacement")).unwrap_err().to_string();
    assert!(error.contains("内容冲突"));
    assert!(error.contains("maps/Shared.BIN：已替换，待核实"));
    assert!(f.document.bin_dirty());
    assert_eq!(f.read(MAP), external);
    fs::write(f.path(MAP), replaced).unwrap();
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(f.read(MAP), external);
}

#[test]
fn undoing_the_failed_target_releases_feedback_without_losing_other_edits() {
    let mut f = Fixture::new();
    f.stage_edit(7);
    let map = edit_tile(&mut f.document, IVec2::ZERO, "Terrain Id", 1);
    f.document.history.record(1, map);
    f.document.history.finish();
    fs::remove_file(f.path(MAP)).unwrap();
    let error = f.attempt(|_, _| panic!("预检失败不得替换")).unwrap_err();
    assert!(error.to_string().contains("maps/Shared.BIN：未写"));
    assert!(f.document.save_feedback().is_some());
    assert!(!f.document.has_unverified());

    let undo = f.document.history.undo_candidate().unwrap();
    edit::apply(&mut f.document, undo).unwrap();
    f.document.record_change(undo);
    f.document.history.undone();
    assert!(f.document.save_feedback().is_none());
    assert!(f.document.btl_dirty());
    assert!(!f.document.bin_dirty());
    assert_eq!(f.save_and_count_replacements(), [STAGE]);
    assert_eq!(f.document.history.redo_candidate(), Some(map));
    assert_eq!(f.document.edit_revision(), 3);
}

#[test]
fn undo_to_verified_output_clears_newer_write_failure() {
    let mut f = Fixture::new();
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    let previous = f.read(MAP);
    f.map_edit(2);
    let error = f.fail(MAP, SaveStep::Replace);
    assert!(error.contains("maps/Shared.BIN：未写（上次输出已核实）"));
    assert_eq!(*f.document.bin_stamp.baseline, previous);
    assert!(!f.document.bin_stamp.has_unverified());
    assert!(f.document.bin_dirty());

    f.map_edit(1);
    assert!(!f.document.dirty());
    assert!(f.document.save_feedback().is_none());
    assert!(f.document.shared_terrain_notice().is_none());
    assert_eq!(f.document.edit_revision(), 3);
    assert!(f.save_and_count_replacements().is_empty());
    assert_eq!(f.read(MAP), previous);
}

#[test]
fn undo_to_original_must_first_verify_the_outstanding_replacement() {
    let mut f = Fixture::new();
    let original = f.read(MAP);
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    f.map_edit(0);
    assert!(f.document.dirty());
    assert!(f.document.bin_stamp.has_unverified());
    assert!(f.document.shared_terrain_notice().unwrap().contains(MAP));
    assert!(f.document.save_feedback().is_some());
    assert_eq!(*f.document.bin_stamp.baseline, original);

    // 磁盘仍是上次输出，恢复原值也必须写回。
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(f.read(MAP), original);
    assert_eq!(f.document.edit_revision(), 2);
    assert!(!f.document.dirty());
}

#[test]
fn missing_pending_target_stays_protected_until_original_is_verified() {
    let mut f = Fixture::new();
    let original = f.read(STAGE);
    f.stage_edit(7);
    f.fail(STAGE, SaveStep::ReadBack);
    f.stage_edit(0);
    fs::remove_file(f.path(STAGE)).unwrap();
    let error = f.attempt(|_, _| panic!("无法读取时不得替换")).unwrap_err();
    assert!(error.to_string().contains("stage/test.btl：已替换，待核实"));
    assert!(f.document.btl_dirty());
    assert_eq!(*f.document.btl_stamp.baseline, original);

    fs::write(f.path(STAGE), original).unwrap();
    assert!(f.save_and_count_replacements().is_empty());
    assert!(f.document.btl_stamp.matches(&fs::metadata(f.path(STAGE)).unwrap()));
    assert!(!f.document.dirty());
    assert!(f.document.save_feedback().is_none());
}

#[test]
fn newer_unverified_output_replaces_only_the_pending_savepoint() {
    let mut f = Fixture::new();
    f.map_edit(1);
    f.fail(MAP, SaveStep::ReadBack);
    let previous = f.read(MAP);
    f.map_edit(2);
    let error = f.fail(MAP, SaveStep::ReadBack);
    assert!(error.contains("已替换，待核实（上次输出已核实）"));
    let current = f.read(MAP);
    assert_eq!(*f.document.bin_stamp.baseline, previous);
    assert!(f.document.bin_stamp.has_unverified());

    f.map_edit(1);
    assert!(f.document.dirty());
    f.map_edit(2);
    assert!(f.save_and_count_replacements().is_empty());
    assert_eq!(*f.document.bin_stamp.baseline, current);
    assert!(!f.document.dirty());
}

#[test]
fn preflight_failure_on_second_target_keeps_first_targets_promoted_differences() {
    let mut f = Fixture::new();
    f.stage_edit(7);
    f.fail(STAGE, SaveStep::ReadBack);
    let previous = f.read(STAGE);
    f.stage_edit(0);
    edit_tile(&mut f.document, IVec2::ZERO, "Belong", 3);
    f.map_edit(1);
    let tile = f.document.bin.topographies.pop().unwrap();
    let error = f.attempt(|_, _| panic!("预检未完成不得替换")).unwrap_err();
    f.document.bin.topographies.push(tile);
    assert!(error.to_string().contains("stage/test.btl：未写（上次输出已核实）"));
    assert_eq!(*f.document.btl_stamp.baseline, previous);

    edit_tile(&mut f.document, IVec2::ZERO, "Belong", 0);
    assert!(f.document.btl_dirty());
    f.stage_edit(7);
    assert!(!f.document.btl_dirty());
    assert!(f.document.bin_dirty());
    assert_eq!(f.save_and_count_replacements(), [MAP]);
    assert_eq!(f.read(STAGE), previous);
}

#[test]
fn save_and_replay_keep_revision_and_history_independent() {
    let mut f = Fixture::new();
    let first = edit_tile(&mut f.document, IVec2::ZERO, "Province", 7);
    assert!(!f.document.history.can_undo());
    f.document.record_change(Change {
        epoch: 0,
        ..first.reversed()
    });
    f.document.record_change(Change {
        before: first.after,
        ..first
    });
    assert!(f.document.btl_dirty());
    f.document.history.record(1, first);
    f.document.history.finish();
    assert_eq!(f.save_and_count_replacements(), [STAGE]);
    assert_eq!(f.document.edit_revision(), 1);

    let undo = f.document.history.undo_candidate().unwrap();
    edit::apply(&mut f.document, undo).unwrap();
    f.document.record_change(undo);
    f.document.history.undone();
    assert!(f.document.btl_dirty());
    let preview = edit_tile(&mut f.document, IVec2::ZERO, "Province", 8);
    f.document.history.record(2, preview);
    let restore = f.document.history.cancel_candidate().unwrap();
    edit::apply(&mut f.document, restore).unwrap();
    f.document.record_change(restore);
    f.document.history.cancelled();
    assert!(f.document.btl_dirty());

    let redo = f.document.history.redo_candidate().unwrap();
    edit::apply(&mut f.document, redo).unwrap();
    f.document.record_change(redo);
    f.document.history.redone();
    assert!(!f.document.dirty());
    assert_eq!(f.document.edit_revision(), 5);
    assert!(f.save_and_count_replacements().is_empty());
}

#[test]
fn history_pruning_does_not_move_the_saved_value() {
    let mut f = Fixture::new();
    f.stage_edit(7);
    assert_eq!(f.save_and_count_replacements(), [STAGE]);
    for value in 8..=320 {
        let change = edit_tile(&mut f.document, IVec2::ZERO, "Province", value);
        let gesture = f.document.edit_revision();
        f.document.history.record(gesture, change);
        f.document.history.finish();
    }
    assert!(f.document.btl_dirty());
    f.stage_edit(7);
    assert!(!f.document.dirty());
    assert!(f.save_and_count_replacements().is_empty());
}
