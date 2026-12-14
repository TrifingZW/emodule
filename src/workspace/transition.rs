//! 工作区操作的确认、准备和提交。

use std::sync::{Mutex, mpsc};

use bevy::{
    ecs::message::{MessageCursor, Messages},
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

use super::*;
use crate::{
    state::SelectedTile,
    ui::EditSession,
    wc4::{
        DirtyTiles, Wc4MapSpawned,
        render::{StageRoot, dispose_render},
        resource::dispose_workspace_assets,
    },
};

/// 一次脏文档确认的编号。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PromptId(u64);

/// 切换授权对应的已提交工作区与文档版本。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Source {
    workspace: u64,
    document: Option<(u64, u64)>,
}

impl Source {
    /// 记录当前编辑版本，不使用准备任务的代次代替活动文档代次。
    fn current(world: &World) -> Self {
        Self {
            workspace: world.resource::<WorkspaceEpoch>().0,
            document: world
                .get_resource::<StageDocument>()
                .map(|document| (document.epoch, document.edit_revision())),
        }
    }

    /// 区分同一文档又有新编辑与整个文档已被替换。
    fn same_document(self, other: Self) -> bool {
        self.workspace == other.workspace
            && self.document.map(|(epoch, _)| epoch) == other.document.map(|(epoch, _)| epoch)
    }
}

/// 可能替换或关闭活动文档的目标。
#[derive(Debug)]
enum Action {
    Open(PathBuf),
    OpenStage(RelPath),
    ReloadStage,
    ReloadWorkspace,
    SetAtlasQuality(AtlasQuality),
    Save,
    Close,
    Quit,
}

/// 等待确认的目标及其来源。
struct Pending {
    id: PromptId,
    source: Source,
    action: Action,
}

/// 界面观察编号，只有请求处理器可以消费授权。
#[derive(Default, Resource)]
pub(crate) struct PendingActionSlot {
    next: u64,
    pending: Option<Pending>,
}

impl PendingActionSlot {
    /// 返回应显示的确认编号。
    pub(crate) fn prompt(&self) -> Option<PromptId> {
        self.pending.as_ref().map(|pending| pending.id)
    }

    /// 区分单独保存共享地形与切换文档的确认。
    pub(crate) fn save_only(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| matches!(pending.action, Action::Save))
    }

    /// 分配新编号，使迟到事件不能回答下一次确认。
    fn issue(&mut self, source: Source, action: Action) {
        self.next = self.next.wrapping_add(1);
        self.pending = Some(Pending {
            id: PromptId(self.next),
            source,
            action,
        });
    }

    /// 取出编号匹配的确认。
    fn take(&mut self, id: PromptId) -> Option<Pending> {
        if self.prompt() != Some(id) {
            return None;
        }
        self.pending.take()
    }
}

/// 待提交的单一候选操作；任务被移除后，其结果不再有提交入口。
struct Preparation {
    source: Source,
    task: Task<Result<Prepared, WorkspaceError>>,
}

/// 工作线程生成的资源尚未进入 ECS。
struct PreparedWorkspaceChange {
    workspace: PreparedWorkspace,
    stage: Option<PreparedStage>,
    stage_error: Option<WorkspaceError>,
    quality: AtlasQuality,
}

/// 一个候选操作所需的完整准备结果。
enum Prepared {
    Stage(Box<PreparedStage>),
    Workspace(Box<PreparedWorkspaceChange>),
}

/// 活动准备任务和原生选择器的接收端。
#[derive(Default, Resource)]
pub(super) struct Operations {
    preparation: Option<Preparation>,
    picker: Option<Mutex<mpsc::Receiver<Option<PathBuf>>>>,
}

/// 在输入处理之后串行消费请求，并在同一次独占访问中提交准备结果。
pub(super) fn handle_requests(
    world: &mut World,
    mut cursor: Local<MessageCursor<WorkspaceRequest>>,
) {
    let queued: Vec<_> =
        cursor.read(world.resource::<Messages<WorkspaceRequest>>()).cloned().collect();
    // 只在本帧确有文档动作时收尾，避免空闲帧提前结束正在进行的编辑手势。
    let blocked =
        queued.iter().any(needs_finish).then(|| finish_edits(world)).and_then(Result::err);
    world.resource_scope(|world, mut operations: Mut<Operations>| {
        let mut automatic_reload = None;
        for request in queued {
            if blocked.is_some() && needs_finish(&request) {
                continue;
            }
            if let WorkspaceRequest::ReloadChangedStage(epoch) = request {
                automatic_reload = Some(epoch);
                continue;
            }
            if handle_request(world, &mut operations, request) {
                if let Some(error) = blocked {
                    world.resource_mut::<WorkspaceNotice>().set("编辑尚未完成", error);
                }
                return;
            }
        }
        poll_picker(world, &mut operations);
        if let Some(epoch) = automatic_reload {
            reload_changed_stage(world, &mut operations, epoch);
        }
        poll_preparation(world, &mut operations);
        if let Some(error) = blocked {
            world.resource_mut::<WorkspaceNotice>().set("编辑尚未完成", error);
        }
    });
}

/// 保存、切换、关闭和确认都需要先收齐当前输入。
fn needs_finish(request: &WorkspaceRequest) -> bool {
    matches!(
        request,
        WorkspaceRequest::Open(_)
            | WorkspaceRequest::OpenStage(_)
            | WorkspaceRequest::ReloadStage
            | WorkspaceRequest::ReloadWorkspace
            | WorkspaceRequest::SetAtlasQuality(_)
            | WorkspaceRequest::Save
            | WorkspaceRequest::Close
            | WorkspaceRequest::RequestQuit
            | WorkspaceRequest::ConfirmSave(_)
            | WorkspaceRequest::ConfirmDiscard(_)
    )
}

/// 非法草稿或失效会话阻止依赖终值的动作，但不丢失已输入内容。
fn finish_edits(world: &mut World) -> Result<(), &'static str> {
    if !world.contains_resource::<EditSession>() {
        return Ok(());
    }
    let Some(mut session) = world.remove_resource::<EditSession>() else {
        return Ok(());
    };
    let result = match world.get_resource_mut::<StageDocument>() {
        Some(mut document) => {
            let document: &mut StageDocument = &mut document;
            session.finish_for_action(document)
        }
        None => Ok(()),
    };
    world.insert_resource(session);
    result
}

/// 处理单个请求；退出后不再处理同批剩余请求。
fn handle_request(
    world: &mut World,
    operations: &mut Operations,
    request: WorkspaceRequest,
) -> bool {
    let action = match request {
        WorkspaceRequest::Open(path) => Action::Open(path),
        WorkspaceRequest::OpenStage(path) => Action::OpenStage(path),
        WorkspaceRequest::ReloadStage => Action::ReloadStage,
        WorkspaceRequest::ReloadChangedStage(_) => return false,
        WorkspaceRequest::ReloadWorkspace => Action::ReloadWorkspace,
        WorkspaceRequest::SetAtlasQuality(quality) => Action::SetAtlasQuality(quality),
        WorkspaceRequest::Close => Action::Close,
        WorkspaceRequest::RequestQuit => Action::Quit,
        WorkspaceRequest::ConfirmSave(id) => return answer(world, operations, id, Answer::Save),
        WorkspaceRequest::ConfirmDiscard(id) => {
            return answer(world, operations, id, Answer::Discard);
        }
        WorkspaceRequest::CancelPending(id) => {
            return answer(world, operations, id, Answer::Cancel);
        }
        WorkspaceRequest::ShowReport => {
            show_report(world);
            return false;
        }
        WorkspaceRequest::Save => Action::Save,
        WorkspaceRequest::PickFolder | WorkspaceRequest::SetLanguage(_) => {
            if operations.preparation.is_some()
                || world.resource::<PendingActionSlot>().prompt().is_some()
            {
                return false;
            }
            match request {
                WorkspaceRequest::PickFolder => pick_folder(operations),
                WorkspaceRequest::SetLanguage(language) => set_language(world, language),
                _ => unreachable!(),
            }
            return false;
        }
    };
    request_action(world, operations, action)
}

/// 自动重载只作用于原先观察到的干净文档，不抢占手动切换或确认。
fn reload_changed_stage(world: &mut World, operations: &mut Operations, epoch: u64) {
    if operations.preparation.is_some()
        || world.resource::<PendingActionSlot>().prompt().is_some()
        || world
            .get_resource::<EditSession>()
            .is_some_and(|session| session.active() || session.blocked())
    {
        world.resource_mut::<FileWatch>().warned = false;
        return;
    }
    let still_current = world.get_resource::<StageDocument>().is_some_and(|document| {
        document.epoch == epoch && !document.dirty() && !document.has_unverified()
    });
    if still_current {
        request_action(world, operations, Action::ReloadStage);
    } else {
        world.resource_mut::<FileWatch>().warned = false;
    }
}

/// 请求替换文档；关闭和退出可取消准备，但仍须检查旧文档。
fn request_action(world: &mut World, operations: &mut Operations, action: Action) -> bool {
    if world.resource::<PendingActionSlot>().prompt().is_some() {
        return false;
    }
    if operations.preparation.is_some() {
        if !matches!(action, Action::Close | Action::Quit) {
            return false;
        }
        operations.preparation = None;
        restore_phases(world);
    }
    if matches!(action, Action::SetAtlasQuality(quality) if quality == world.resource::<EditorSettings>().atlas_quality)
    {
        return false;
    }
    let source = Source::current(world);
    if matches!(action, Action::Save) {
        if world.get_resource::<StageDocument>().is_some_and(|document| document.bin_dirty()) {
            world.resource_mut::<PendingActionSlot>().issue(source, action);
        } else {
            save_and_report(world);
        }
        return false;
    }
    operations.picker = None;
    if world.get_resource::<StageDocument>().is_some_and(StageDocument::dirty) {
        world.resource_mut::<PendingActionSlot>().issue(source, action);
        return false;
    }
    begin(world, operations, source, action)
}

/// 用户对一次确认的明确决定。
enum Answer {
    Save,
    Discard,
    Cancel,
}

/// 消费授权，不清除旧状态、不重新排队普通切换请求。
fn answer(world: &mut World, operations: &mut Operations, id: PromptId, answer: Answer) -> bool {
    let Some(Pending {
        source,
        action,
        ..
    }) = world.resource_mut::<PendingActionSlot>().take(id)
    else {
        return false;
    };
    if matches!(answer, Answer::Cancel)
        || (matches!(action, Action::Save) && matches!(answer, Answer::Discard))
    {
        return false;
    }
    let current = Source::current(world);
    if current != source {
        if current.same_document(source) {
            world.resource_mut::<PendingActionSlot>().issue(current, action);
        }
        return false;
    }
    if matches!(action, Action::Save) {
        save_and_report(world);
        return false;
    }
    if matches!(answer, Answer::Save)
        && let Err(error) = save(world)
    {
        // 重试使用新编号。不能用同帧重复点击自动重试未知结果。
        world.resource_mut::<PendingActionSlot>().issue(source, action);
        if world.get_resource::<StageDocument>().and_then(StageDocument::save_feedback).is_none() {
            world.resource_mut::<WorkspaceNotice>().set("保存未完成", error.to_string());
        }
        return false;
    }
    begin(world, operations, source, action)
}

/// 保存当前文档；没有活动文档时不写盘。
fn save(world: &mut World) -> Result<(), WorkspaceError> {
    if !world.contains_resource::<StageDocument>() {
        return Ok(());
    }
    world.resource_scope(|world, mut document: Mut<StageDocument>| {
        let workspace = world
            .get_resource::<Workspace>()
            .ok_or_else(|| WorkspaceError::new("没有可写入的工作区"))?;
        loader::save_document(workspace, &mut document)
    })
}

/// 单独保存失败时显示分文件结果，同时保留文档供重试。
fn save_and_report(world: &mut World) {
    if let Err(error) = save(world) {
        world.resource_mut::<WorkspaceNotice>().set("保存未完成", error.to_string());
    }
}

/// 执行已通过守卫的目标，异步动作保留旧文档直至候选成功提交。
fn begin(world: &mut World, operations: &mut Operations, source: Source, action: Action) -> bool {
    match action {
        Action::Quit => {
            world.resource_mut::<Messages<AppExit>>().write(AppExit::Success);
            return true;
        }
        Action::Save => unreachable!("单独保存不替换文档"),
        Action::Close => close(world),
        Action::Open(path) => begin_workspace(world, operations, source, path, None),
        Action::ReloadWorkspace | Action::SetAtlasQuality(_) => {
            let quality = if let Action::SetAtlasQuality(quality) = action {
                Some(quality)
            } else {
                None
            };
            if let Some(path) =
                world.get_resource::<Workspace>().map(|workspace| workspace.selected_root.clone())
            {
                begin_workspace(world, operations, source, path, quality);
            } else if let Some(quality) = quality {
                world.resource_mut::<EditorSettings>().atlas_quality = quality;
            }
        }
        Action::OpenStage(path) => begin_stage(world, operations, source, &path),
        Action::ReloadStage => {
            if let Some(path) =
                world.get_resource::<StageDocument>().map(|document| document.stage.path.clone())
            {
                begin_stage(world, operations, source, &path);
            }
        }
    }
    false
}

/// 获取支持的场景目录项；不为无法打开的条目启动任务。
fn stage_entry<'a>(
    catalog: &'a WorkspaceCatalog,
    path: &RelPath,
) -> Result<&'a catalog::StageEntry, WorkspaceError> {
    let entry = catalog
        .stages
        .iter()
        .find(|entry| &entry.path == path)
        .ok_or_else(|| WorkspaceError::new(format!("场景不存在: {path}")))?;
    if !entry.supported {
        return Err(WorkspaceError::new(format!("暂不支持该场景格式: {path}")));
    }
    Ok(entry)
}

/// 准备所选场景，立即拒绝时不改变活动场景阶段。
fn begin_stage(world: &mut World, operations: &mut Operations, source: Source, path: &RelPath) {
    let Some(workspace) = world.get_resource::<Workspace>().cloned() else {
        return;
    };
    let Some(catalog) = world.get_resource::<WorkspaceCatalog>() else {
        return;
    };
    let entry = match stage_entry(catalog, path) {
        Ok(entry) => entry.clone(),
        Err(error) => {
            report_failure(world, "无法打开场景", error);
            return;
        }
    };
    let Some(maps) = world.get_resource::<Wc4Assets>().map(|assets| assets.maps.clone()) else {
        return;
    };
    let epoch = next_stage_epoch(world);
    *world.resource_mut::<StagePhase>() = StagePhase::Preparing;
    operations.preparation = Some(Preparation {
        source,
        task: AsyncComputeTaskPool::get().spawn(async move {
            loader::prepare_stage(&workspace, &entry, &maps, epoch)
                .map(|stage| Prepared::Stage(Box::new(stage)))
        }),
    });
}

/// 准备资源和自动恢复的场景。重开同一工作区必须先恢复其活动场景。
fn begin_workspace(
    world: &mut World,
    operations: &mut Operations,
    source: Source,
    path: PathBuf,
    quality: Option<AtlasQuality>,
) {
    let mut settings = world.resource::<EditorSettings>().clone();
    if let Some(quality) = quality {
        settings.atlas_quality = quality;
    }
    let active = world
        .get_resource::<Workspace>()
        .zip(world.get_resource::<StageDocument>())
        .map(|(workspace, document)| (workspace.assets_root.clone(), document.stage.path.clone()));
    let requested = world.resource_mut::<AutoOpen>().stage.take();
    let epoch = next_stage_epoch(world);
    *world.resource_mut::<WorkspacePhase>() = WorkspacePhase::Preparing;
    operations.preparation = Some(Preparation {
        source,
        task: AsyncComputeTaskPool::get().spawn(async move {
            let workspace = assets::prepare_workspace(&path, &settings)?;
            let root = &workspace.workspace.assets_root;
            let selected = active
                .filter(|(active_root, _)| active_root == root)
                .map(|(_, path)| path)
                .or_else(|| {
                    requested.as_deref().and_then(|path| {
                        resolve_requested_stage(&workspace.workspace, &workspace.catalog, path)
                    })
                })
                .or_else(|| {
                    settings
                        .last_stage(root)
                        .filter(|path| stage_entry(&workspace.catalog, path).is_ok())
                })
                .or_else(|| {
                    (workspace.catalog.stages.len() == 1)
                        .then(|| workspace.catalog.stages[0].path.clone())
                });
            let result = selected
                .as_ref()
                .map(|path| {
                    let entry = stage_entry(&workspace.catalog, path)?;
                    loader::prepare_stage(&workspace.workspace, entry, &workspace.maps, epoch)
                })
                .transpose();
            let (stage, stage_error) = match result {
                Ok(stage) => (stage, None),
                Err(error) if source.document.is_some() => return Err(error),
                Err(error) => (None, Some(error)),
            };
            Ok(Prepared::Workspace(Box::new(PreparedWorkspaceChange {
                workspace,
                stage,
                stage_error,
                quality: settings.atlas_quality,
            })))
        }),
    });
}

/// 分配候选场景的代次。
fn next_stage_epoch(world: &mut World) -> u64 {
    let mut epoch = world.resource_mut::<StageEpoch>();
    epoch.0 = epoch.0.wrapping_add(1);
    epoch.0
}

/// 发布尚未过期的任务结果。
fn poll_preparation(world: &mut World, operations: &mut Operations) {
    let Some(preparation) = &mut operations.preparation else {
        return;
    };
    let Some(result) = check_ready(&mut preparation.task) else {
        return;
    };
    let source = preparation.source;
    operations.preparation = None;
    finish_preparation(world, source, result);
}

/// 源文档不再匹配时，候选结果不能更新活动资源或最近记录。
fn finish_preparation(world: &mut World, source: Source, result: Result<Prepared, WorkspaceError>) {
    let opening_workspace = *world.resource::<WorkspacePhase>() == WorkspacePhase::Preparing;
    restore_phases(world);
    if Source::current(world) != source {
        world
            .resource_mut::<WorkspaceNotice>()
            .set("切换已取消", "准备期间原文档发生变化，已保留当前修改。");
        return;
    }
    match result {
        Ok(Prepared::Stage(stage)) => commit_stage(world, *stage),
        Ok(Prepared::Workspace(change)) => commit_workspace(world, *change),
        Err(error) if opening_workspace => {
            if !world.contains_resource::<Workspace>() {
                *world.resource_mut::<WorkspacePhase>() = WorkspacePhase::Failed;
                world.resource_mut::<EditorSettings>().forget_last_workspace();
            }
            report_failure(world, "打开工作区失败", error);
        }
        Err(error) => {
            if !world.contains_resource::<StageDocument>() {
                *world.resource_mut::<StagePhase>() = StagePhase::Failed;
            }
            report_failure(world, "加载场景失败", error);
        }
    }
}

/// 结束准备状态，不修改活动文档、选择和脏格。
fn restore_phases(world: &mut World) {
    if *world.resource::<WorkspacePhase>() == WorkspacePhase::Preparing {
        let phase = if world.contains_resource::<Workspace>() {
            WorkspacePhase::Ready
        } else {
            WorkspacePhase::Empty
        };
        *world.resource_mut::<WorkspacePhase>() = phase;
    }
    if *world.resource::<StagePhase>() == StagePhase::Preparing {
        let phase = if world.contains_resource::<StageDocument>() {
            StagePhase::Ready
        } else {
            StagePhase::None
        };
        *world.resource_mut::<StagePhase>() = phase;
    }
}

/// 发布当前失败，不清除已提交工作区的摘要。
fn report_failure(world: &mut World, title: &str, error: WorkspaceError) {
    let message = error.to_string();
    error!("{title}: {message}");
    world.resource_mut::<WorkspaceReport>().errors.push(message.clone());
    world.resource_mut::<WorkspaceNotice>().set(title, message);
}

/// 更新场景和最近记录，保留工作区图集。
fn commit_stage(world: &mut World, stage: PreparedStage) {
    remove_stage(world);
    let path = stage.stage.path.clone();
    let root = world.resource::<Workspace>().assets_root.clone();
    world.insert_resource(loader::commit_stage(stage));
    *world.resource_mut::<StagePhase>() = StagePhase::Ready;
    world.resource_mut::<WorkspaceReport>().errors.clear();
    world.resource_mut::<EditorSettings>().set_last_stage(&root, Some(path));
}

/// 发布完整的工作区候选资源、有效偏好与自动恢复的场景。
fn commit_workspace(world: &mut World, change: PreparedWorkspaceChange) {
    let PreparedWorkspaceChange {
        mut workspace,
        stage,
        stage_error,
        quality,
    } = change;
    let root = workspace.workspace.clone();
    let catalog = std::mem::take(&mut workspace.catalog);
    let report = WorkspaceReport {
        errors: Vec::new(),
        warnings: std::mem::take(&mut workspace.warnings),
        summary: std::mem::take(&mut workspace.summary),
    };
    {
        let mut settings = world.resource_mut::<EditorSettings>();
        let last_stage = stage.as_ref().map(|stage| stage.stage.path.clone()).or_else(|| {
            settings
                .last_stage(&root.assets_root)
                .filter(|path| stage_entry(&catalog, path).is_ok())
        });
        settings.remember(
            root.selected_root.clone(),
            root.assets_root.clone(),
            root.name.clone(),
            last_stage,
        );
        settings.language = std::mem::take(&mut workspace.language);
        settings.atlas_quality = quality;
    }
    remove_stage(world);
    dispose_workspace_assets(world);
    let assets = build_assets(workspace, &mut world.resource_mut::<Assets<Image>>());
    world.insert_resource(root);
    world.insert_resource(catalog);
    world.insert_resource(assets);
    world.insert_resource(report);
    advance_workspace_epoch(world);
    *world.resource_mut::<WorkspacePhase>() = WorkspacePhase::Ready;
    if let Some(stage) = stage {
        world.insert_resource(loader::commit_stage(stage));
        *world.resource_mut::<StagePhase>() = StagePhase::Ready;
    } else if let Some(error) = stage_error {
        *world.resource_mut::<StagePhase>() = StagePhase::Failed;
        report_failure(world, "加载场景失败", error);
    }
}

/// 销毁场景实体之后释放其渲染资源。
fn remove_stage(world: &mut World) {
    let roots: Vec<_> = world.query_filtered::<Entity, With<StageRoot>>().iter(world).collect();
    for root in roots {
        world.despawn(root);
    }
    dispose_render(world);
    world.remove_resource::<StageDocument>();
    world.remove_resource::<Wc4MapSpawned>();
    if let Some(mut session) = world.get_resource_mut::<EditSession>() {
        session.reset();
    }
    world.insert_resource(SelectedTile::default());
    world.resource_mut::<DirtyTiles>().clear();
    world.resource_mut::<FileWatch>().warned = false;
    *world.resource_mut::<StagePhase>() = StagePhase::None;
}

/// 标记旧资源选择器的工作区身份已经失效。
fn advance_workspace_epoch(world: &mut World) {
    let mut epoch = world.resource_mut::<WorkspaceEpoch>();
    epoch.0 = epoch.0.wrapping_add(1);
}

/// 关闭已授权的文档，保留可手动打开的最近记录。
fn close(world: &mut World) {
    remove_stage(world);
    dispose_workspace_assets(world);
    world.remove_resource::<Workspace>();
    world.remove_resource::<WorkspaceCatalog>();
    world.resource_mut::<EditorSettings>().forget_last_workspace();
    world.insert_resource(WorkspaceReport::default());
    world.insert_resource(WorkspaceNotice::default());
    *world.resource_mut::<WorkspacePhase>() = WorkspacePhase::Empty;
    advance_workspace_epoch(world);
}

/// 打开一个原生选择器，禁止并行选择。
fn pick_folder(operations: &mut Operations) {
    if operations.picker.is_some() {
        return;
    }
    let (sender, receiver) = mpsc::channel();
    operations.picker = Some(Mutex::new(receiver));
    std::thread::spawn(move || {
        let selected = rfd::FileDialog::new().set_title("选择 MOD 工作区").pick_folder();
        let _ = sender.send(selected);
    });
}

/// 将选择结果交回统一的切换入口。
fn poll_picker(world: &mut World, operations: &mut Operations) {
    let Some(mut picker) = operations.picker.take() else {
        return;
    };
    let Ok(receiver) = picker.get_mut() else {
        return;
    };
    match receiver.try_recv() {
        Ok(Some(path)) => {
            request_action(world, operations, Action::Open(path));
        }
        Err(mpsc::TryRecvError::Empty) => operations.picker = Some(picker),
        _ => {}
    }
}

/// 切换语言时仅更新城市名称，不替换场景或图集。
fn set_language(world: &mut World, language: String) {
    let mut warnings = Vec::new();
    if let Some((workspace, catalog)) =
        world.get_resource::<Workspace>().zip(world.get_resource::<WorkspaceCatalog>())
        && world.contains_resource::<Wc4Assets>()
    {
        let loaded =
            assets::load_city_names(workspace, &catalog.languages, &language, &mut warnings);
        world.resource_mut::<EditorSettings>().language = loaded.language.clone();
        if loaded.loaded {
            world.resource_mut::<Wc4Assets>().city_names = loaded.names;
            world.insert_resource(CityNamesRevision);
        } else {
            world.resource_mut::<WorkspaceNotice>().set(
                "城市名称表不可用",
                format!("无法加载语言 {}，已保留现有城市名。", loaded.language),
            );
        }
        world.resource_mut::<WorkspaceReport>().warnings.extend(warnings);
    } else {
        world.resource_mut::<EditorSettings>().language = language;
    }
}

/// 显示当前工作区的资源报告。
fn show_report(world: &mut World) {
    let report = world.resource::<WorkspaceReport>();
    let lines = report
        .errors
        .iter()
        .map(|line| format!("错误: {line}"))
        .chain(report.warnings.iter().map(|line| format!("警告: {line}")))
        .chain(report.summary.iter().map(|line| format!("信息: {line}")))
        .collect::<Vec<_>>();
    let body = if lines.is_empty() {
        "尚未加载工作区或没有可报告的资源".to_owned()
    } else {
        lines.join("\n")
    };
    world.resource_mut::<WorkspaceNotice>().set("Workspace 资源报告", body);
}

#[cfg(test)]
#[path = "transition_tests.rs"]
mod tests;
