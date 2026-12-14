//! 回归用例使用内存文档，不访问真实工作区。

use std::path::PathBuf;

use super::*;
use crate::wc4::{
    bin::Bin,
    btl::Btl,
    document::FileStamp,
    edit::{Change, Target},
};

/// 以一次实际字段差异标记场景脏，不另造生产标脏路径。
fn record(document: &mut StageDocument, before: i32, after: i32) {
    document.record_change(Change {
        epoch: document.epoch,
        target: Target::Tile {
            grid: IVec2::ZERO,
            field: 12,
        },
        before,
        after,
    });
}

/// 构造一个有旧场景和地块选择的编辑器状态，目录中不存在目标场景。
fn editor() -> (World, Operations) {
    let path = RelPath::parse("stage/current.btl").unwrap();
    let entry = catalog::StageEntry {
        path: path.clone(),
        name: "current".into(),
        category: String::new(),
        size: 0,
        header: None,
        supported: true,
    };
    let stamp = FileStamp::default();
    let mut world = World::new();
    world.insert_resource(Workspace {
        id: "test".into(),
        selected_root: PathBuf::from("test"),
        assets_root: PathBuf::from("test"),
        kind: layout::WorkspaceKind::AssetsRoot,
        name: "test".into(),
    });
    world.insert_resource(WorkspaceCatalog {
        stages: vec![entry.clone()],
        ..default()
    });
    world.insert_resource(WorkspaceEpoch(1));
    world.insert_resource(StageEpoch(1));
    world.insert_resource(WorkspacePhase::Ready);
    world.insert_resource(StagePhase::Ready);
    world.init_resource::<WorkspaceReport>();
    world.init_resource::<WorkspaceNotice>();
    world.init_resource::<PendingActionSlot>();
    world.init_resource::<EditorSettings>();
    world.init_resource::<DirtyTiles>();
    world.init_resource::<FileWatch>();
    world.insert_resource(SelectedTile::at(IVec2::ZERO));
    let mut document = StageDocument {
        epoch: 1,
        stage: entry,
        map: catalog::MapEntry {
            id: 0,
            name: "current".into(),
            file: path,
            pixel_width: 0,
            pixel_height: 0,
        },
        btl: Btl {
            province_vec: vec![7],
            ..default()
        },
        bin: Bin::default(),
        embedded_terrain: true,
        btl_saveable: true,
        bin_saveable: true,
        history: Default::default(),
        btl_stamp: stamp.clone(),
        bin_stamp: stamp,
        edit_revision: 0,
        save_feedback: None,
    };
    record(&mut document, 0, 7);
    world.insert_resource(document);
    (world, Operations::default())
}

/// 放弃授权后，目标被目录拒绝仍保留编辑、选区和保存资格。
#[test]
fn rejected_target_keeps_dirty_document() {
    let (mut world, mut operations) = editor();
    handle_request(
        &mut world,
        &mut operations,
        WorkspaceRequest::OpenStage(RelPath::parse("stage/missing.btl").unwrap()),
    );
    let id = world.resource::<PendingActionSlot>().prompt().unwrap();
    handle_request(&mut world, &mut operations, WorkspaceRequest::ConfirmDiscard(id));
    let document = world.resource::<StageDocument>();
    assert!(document.dirty());
    assert_eq!(document.btl.province_vec, [7]);
    assert_eq!(world.resource::<SelectedTile>().get(), Some(IVec2::ZERO));
    assert_eq!(*world.resource::<StagePhase>(), StagePhase::Ready);
    assert!(world.resource::<WorkspaceNotice>().0.is_some());
    assert_eq!(world.resource::<PendingActionSlot>().prompt(), None);
}

/// 同一文档有新编辑时必须重新确认，旧弹窗不能取消或关闭任何新操作。
#[test]
fn new_edit_invalidates_old_confirmation() {
    let (mut world, mut operations) = editor();
    handle_request(&mut world, &mut operations, WorkspaceRequest::Close);
    let old = world.resource::<PendingActionSlot>().prompt().unwrap();
    {
        let mut document = world.resource_mut::<StageDocument>();
        document.btl.province_vec[0] = 8;
        record(&mut document, 7, 8);
    }
    handle_request(&mut world, &mut operations, WorkspaceRequest::ConfirmDiscard(old));
    let current = world.resource::<PendingActionSlot>().prompt().unwrap();
    assert_ne!(old, current);
    for request in [WorkspaceRequest::CancelPending(old), WorkspaceRequest::ConfirmDiscard(old)] {
        handle_request(&mut world, &mut operations, request);
    }
    assert_eq!(world.resource::<PendingActionSlot>().prompt(), Some(current));
    assert_eq!(world.resource::<StageDocument>().btl.province_vec, [8]);
    handle_request(&mut world, &mut operations, WorkspaceRequest::ConfirmDiscard(current));
    assert!(!world.contains_resource::<StageDocument>());
    assert!(!world.contains_resource::<Workspace>());
}

/// 取消单独保存共享地形不会写盘或关闭文档。
#[test]
fn shared_terrain_save_requires_confirmation() {
    let (mut world, mut operations) = editor();
    {
        let mut document = world.resource_mut::<StageDocument>();
        document.embedded_terrain = false;
        document.map.file = RelPath::parse("world.bin").unwrap();
        let epoch = document.epoch;
        document.record_change(Change {
            epoch,
            target: Target::Tile {
                grid: IVec2::ZERO,
                field: 0,
            },
            before: 0,
            after: 1,
        });
    }
    handle_request(&mut world, &mut operations, WorkspaceRequest::Save);
    let pending = world.resource::<PendingActionSlot>();
    assert!(pending.save_only());
    let id = pending.prompt().unwrap();
    handle_request(&mut world, &mut operations, WorkspaceRequest::CancelPending(id));
    let document = world.resource::<StageDocument>();
    assert!(document.btl_dirty() && document.bin_dirty());
    assert!(document.save_feedback().is_none());
}

/// 保存失败不能继续关闭；旧按钮事件不能答复重试提示。
#[test]
fn failed_save_does_not_continue_pending_close() {
    let (mut world, mut operations) = editor();
    world.resource_mut::<StageDocument>().btl_saveable = false;
    handle_request(&mut world, &mut operations, WorkspaceRequest::Close);
    let first = world.resource::<PendingActionSlot>().prompt().unwrap();
    handle_request(&mut world, &mut operations, WorkspaceRequest::ConfirmSave(first));
    let retry = world.resource::<PendingActionSlot>().prompt().unwrap();
    assert_ne!(first, retry);
    handle_request(&mut world, &mut operations, WorkspaceRequest::ConfirmDiscard(first));
    assert_eq!(world.resource::<PendingActionSlot>().prompt(), Some(retry));
    let document = world.resource::<StageDocument>();
    assert!(document.dirty());
    assert!(document.save_feedback().unwrap().contains("stage/current.btl"));
}

/// 失败或过期的后台结果不覆盖旧文档、选区，也不提交画质偏好。
#[test]
fn failed_and_stale_preparation_keep_committed_state() {
    let (mut world, _) = editor();
    let source = Source::current(&world);
    let quality = world.resource::<EditorSettings>().atlas_quality;
    *world.resource_mut::<WorkspacePhase>() = WorkspacePhase::Preparing;
    finish_preparation(&mut world, source, Err(WorkspaceError::new("准备失败")));
    assert_eq!(*world.resource::<WorkspacePhase>(), WorkspacePhase::Ready);
    assert_eq!(world.resource::<EditorSettings>().atlas_quality, quality);
    assert!(world.resource::<StageDocument>().dirty());

    *world.resource_mut::<StagePhase>() = StagePhase::Preparing;
    {
        let mut document = world.resource_mut::<StageDocument>();
        record(&mut document, 7, 8);
    }
    finish_preparation(&mut world, source, Err(WorkspaceError::new("旧任务的错误")));
    assert_eq!(*world.resource::<StagePhase>(), StagePhase::Ready);
    assert_eq!(world.resource::<WorkspaceReport>().errors, ["准备失败"]);
    assert_eq!(world.resource::<SelectedTile>().get(), Some(IVec2::ZERO));
}
