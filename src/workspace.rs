//! Workspace 插件、加载状态机与场景切换。

mod assets;
pub(crate) mod catalog;
pub(crate) mod error;
mod layout;
mod loader;
pub(crate) mod rel_path;
mod settings;
pub(crate) mod text;

use std::{
    path::PathBuf,
    sync::{
        Mutex,
        mpsc::{self, Receiver},
    },
};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

pub(crate) use assets::PreparedWorkspace;
pub(crate) use catalog::{MapCatalog, WorkspaceCatalog};
pub(crate) use error::WorkspaceError;
pub(crate) use layout::Workspace;
pub(crate) use loader::PreparedStage;
pub(crate) use rel_path::RelPath;
pub(crate) use settings::{AtlasQuality, EditorSettings, SettingsStore};

/// 单个资源文件的读取上限。
pub(crate) const MAX_FILE_SIZE: u64 = 512 * 1024 * 1024;

use crate::{
    state::SelectedTile,
    wc4::{
        DirtyTiles, Wc4Assets, Wc4MapSpawned,
        document::StageDocument,
        render::{StageRoot, dispose_render},
        resource::{Atlas, SpriteSheet, TextureImage, dispose_workspace_assets},
    },
};

/// Workspace 加载阶段。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Resource)]
pub(crate) enum WorkspacePhase {
    /// 尚未打开工作区。
    #[default]
    Empty,
    /// 正在准备工作区。
    Preparing,
    /// 工作区已就绪。
    Ready,
    /// 工作区加载失败。
    Failed,
}

/// 场景加载阶段。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Resource)]
pub(crate) enum StagePhase {
    /// 没有活动场景。
    #[default]
    None,
    /// 正在准备场景。
    Preparing,
    /// 场景已就绪。
    Ready,
    /// 场景加载失败。
    Failed,
}

/// Workspace 资源报告。
#[derive(Clone, Debug, Default, Resource)]
pub(crate) struct WorkspaceReport {
    /// 错误摘要。
    pub(crate) errors: Vec<String>,
    /// 警告摘要。
    pub(crate) warnings: Vec<String>,
    /// 信息摘要。
    pub(crate) summary: Vec<String>,
}

/// 面向用户的提示。
#[derive(Clone, Debug, Default, Resource)]
pub(crate) struct WorkspaceNotice(pub Option<Notice>);

/// 提示内容。
#[derive(Clone, Debug)]
pub(crate) struct Notice {
    /// 标题。
    pub(crate) title: String,
    /// 正文。
    pub(crate) body: String,
}

impl WorkspaceNotice {
    /// 设置提示。
    pub(crate) fn set(&mut self, title: impl Into<String>, body: impl Into<String>) {
        self.0 = Some(Notice {
            title: title.into(),
            body: body.into(),
        });
    }
}

/// 工作区代际。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct WorkspaceEpoch(pub u64);

/// 场景加载代际。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct StageEpoch(pub u64);

/// 城市名称表代际。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct CityNamesRevision;

/// Workspace 请求。
#[derive(Clone, Debug, Message)]
pub(crate) enum WorkspaceRequest {
    /// 打开文件夹选择器。
    PickFolder,
    /// 打开指定目录。
    Open(PathBuf),
    /// 关闭当前工作区。
    Close,
    /// 打开指定场景。
    OpenStage(RelPath),
    /// 重新加载当前场景。
    ReloadStage,
    /// 重新加载当前工作区。
    ReloadWorkspace,
    /// 保存当前场景。
    Save,
    /// 保存并继续挂起的操作。
    ConfirmSave,
    /// 放弃修改并继续挂起的操作。
    ConfirmDiscard,
    /// 取消挂起的操作。
    CancelPending,
    /// 切换城市名语言。
    SetLanguage(String),
    /// 切换图集画质。
    SetAtlasQuality(AtlasQuality),
    /// 显示资源报告。
    ShowReport,
    /// 请求退出。
    RequestQuit,
    /// 已确认退出。
    QuitConfirmed,
}

/// 等待用户确认的操作。
#[derive(Clone, Debug)]
pub(crate) enum PendingAction {
    /// 打开工作区。
    OpenWorkspace(PathBuf),
    /// 打开场景。
    OpenStage(RelPath),
    /// 关闭工作区。
    CloseWorkspace,
    /// 重新加载场景。
    ReloadStage,
    /// 重新加载工作区。
    ReloadWorkspace,
    /// 切换图集画质并重新加载工作区。
    SetAtlasQuality(AtlasQuality),
    /// 退出。
    Quit,
}

impl PendingAction {
    /// 转换回请求。
    fn request(self) -> WorkspaceRequest {
        match self {
            Self::OpenWorkspace(path) => WorkspaceRequest::Open(path),
            Self::OpenStage(path) => WorkspaceRequest::OpenStage(path),
            Self::CloseWorkspace => WorkspaceRequest::Close,
            Self::ReloadStage => WorkspaceRequest::ReloadStage,
            Self::ReloadWorkspace => WorkspaceRequest::ReloadWorkspace,
            Self::SetAtlasQuality(quality) => WorkspaceRequest::SetAtlasQuality(quality),
            Self::Quit => WorkspaceRequest::QuitConfirmed,
        }
    }
}

/// 挂起的操作。
#[derive(Clone, Debug, Default, Resource)]
pub(crate) struct PendingActionSlot(pub Option<PendingAction>);

/// 异步 Workspace 任务。
#[derive(Resource, Default)]
struct WorkspaceTask {
    epoch: u64,
    task: Option<Task<Result<PreparedWorkspace, WorkspaceError>>>,
}

/// 异步场景任务。
#[derive(Resource, Default)]
struct StageTaskSlot {
    epoch: u64,
    task: Option<Task<Result<PreparedStage, WorkspaceError>>>,
}

/// 文件夹选择器状态。
#[derive(Resource, Default)]
struct FolderPicker {
    receiver: Option<Mutex<Receiver<Option<PathBuf>>>>,
}

/// 自动打开上次工作区。
#[derive(Resource, Default)]
struct AutoOpen {
    workspace: Option<PathBuf>,
    stage: Option<PathBuf>,
}

/// 当前场景文件变化监视。
#[derive(Resource)]
struct FileWatch {
    timer: Timer,
    warned: bool,
}

impl Default for FileWatch {
    fn default() -> Self {
        Self {
            timer: Timer::from_seconds(1.0, TimerMode::Repeating),
            warned: false,
        }
    }
}

/// Workspace 插件。
pub(crate) struct WorkspacePlugin;

impl Plugin for WorkspacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorkspacePhase>()
            .init_resource::<StagePhase>()
            .init_resource::<WorkspaceReport>()
            .init_resource::<WorkspaceNotice>()
            .init_resource::<WorkspaceEpoch>()
            .init_resource::<StageEpoch>()
            .init_resource::<CityNamesRevision>()
            .init_resource::<PendingActionSlot>()
            .init_resource::<WorkspaceTask>()
            .init_resource::<StageTaskSlot>()
            .init_resource::<FolderPicker>()
            .init_resource::<AutoOpen>()
            .init_resource::<FileWatch>()
            .add_message::<WorkspaceRequest>()
            .add_systems(Startup, load_settings)
            .add_systems(Update, queue_auto_open)
            .add_systems(Update, handle_requests.after(queue_auto_open))
            .add_systems(
                Update,
                (poll_folder_picker, poll_workspace_task, poll_stage_task).after(handle_requests),
            )
            .add_systems(Update, (watch_stage_files, save_settings));
    }
}

/// 加载设置并排队自动打开。
fn load_settings(mut commands: Commands, mut auto_open: ResMut<AutoOpen>) {
    let store = SettingsStore::discover();
    let settings = store.load();
    let mut workspace = None;
    let mut stage = None;

    for argument in std::env::args_os().skip(1).map(PathBuf::from) {
        if argument.is_dir() {
            workspace = Some(argument);
        } else if argument
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("btl"))
        {
            stage = Some(argument);
        }
    }

    auto_open.workspace = workspace.or_else(|| settings.last_workspace.clone());
    auto_open.stage = stage;
    commands.insert_resource(settings);
    commands.insert_resource(store);
}

/// 将自动打开转换为请求。
fn queue_auto_open(mut auto_open: ResMut<AutoOpen>, mut requests: MessageWriter<WorkspaceRequest>) {
    if let Some(path) = auto_open.workspace.take() {
        requests.write(WorkspaceRequest::Open(path));
    }
}

/// 持久化设置变化。
fn save_settings(settings: Res<EditorSettings>, store: Res<SettingsStore>) {
    if settings.is_changed()
        && let Err(error) = store.save(&settings)
    {
        error!("保存编辑器设置失败: {error}");
    }
}

/// 请求处理所需的 Workspace 状态。
#[derive(SystemParam)]
struct RequestState<'w> {
    phase: ResMut<'w, WorkspacePhase>,
    stage_phase: ResMut<'w, StagePhase>,
    epoch: ResMut<'w, WorkspaceEpoch>,
    stage_epoch: ResMut<'w, StageEpoch>,
    workspace_task: ResMut<'w, WorkspaceTask>,
    stage_task: ResMut<'w, StageTaskSlot>,
    pending: ResMut<'w, PendingActionSlot>,
    report: ResMut<'w, WorkspaceReport>,
    notice: ResMut<'w, WorkspaceNotice>,
    picker: ResMut<'w, FolderPicker>,
    settings: ResMut<'w, EditorSettings>,
    dirty_tiles: ResMut<'w, DirtyTiles>,
    document: Option<ResMut<'w, StageDocument>>,
    workspace: Option<Res<'w, Workspace>>,
    catalog: Option<Res<'w, WorkspaceCatalog>>,
    wc4_assets: Option<ResMut<'w, Wc4Assets>>,
}

/// 处理所有 Workspace 请求。
fn handle_requests(
    mut requests: ParamSet<(MessageReader<WorkspaceRequest>, MessageWriter<WorkspaceRequest>)>,
    mut commands: Commands,
    state: RequestState,
    mut app_exit: MessageWriter<AppExit>,
    roots: Query<Entity, With<StageRoot>>,
) {
    let queued = {
        let mut reader = requests.p0();
        reader.read().cloned().collect::<Vec<_>>()
    };
    let mut request_writer = requests.p1();
    let RequestState {
        mut phase,
        mut stage_phase,
        mut epoch,
        mut stage_epoch,
        mut workspace_task,
        mut stage_task,
        mut pending,
        mut report,
        mut notice,
        mut picker,
        mut settings,
        mut dirty_tiles,
        mut document,
        workspace,
        catalog,
        mut wc4_assets,
    } = state;

    for request in queued {
        match request.clone() {
            WorkspaceRequest::PickFolder => {
                if picker.receiver.is_none() {
                    let (sender, receiver) = mpsc::channel();
                    picker.receiver = Some(Mutex::new(receiver));
                    std::thread::spawn(move || {
                        let result =
                            rfd::FileDialog::new().set_title("选择 MOD 工作区").pick_folder();
                        let _ = sender.send(result);
                    });
                }
            }
            WorkspaceRequest::Open(path) => {
                if !guard_dirty(
                    PendingAction::OpenWorkspace(path.clone()),
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) {
                    begin_workspace(
                        path,
                        &settings,
                        &mut workspace_task,
                        &mut phase,
                        &mut epoch,
                        &mut report,
                        &mut commands,
                    );
                }
            }
            WorkspaceRequest::Close => {
                if !guard_dirty(
                    PendingAction::CloseWorkspace,
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) {
                    close_workspace(
                        &mut commands,
                        &mut phase,
                        &mut stage_phase,
                        &mut epoch,
                        &mut stage_epoch,
                        &mut settings,
                        &mut dirty_tiles,
                        &mut report,
                        &mut notice,
                        &roots,
                    );
                }
            }
            WorkspaceRequest::OpenStage(path) => {
                if !guard_dirty(
                    PendingAction::OpenStage(path.clone()),
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) {
                    let Some(workspace) = workspace.as_deref() else {
                        continue;
                    };
                    let Some(catalog) = catalog.as_deref() else {
                        continue;
                    };
                    let assets = wc4_assets.as_deref();
                    let maps = assets.map(|assets| &assets.maps);
                    begin_stage(
                        workspace,
                        catalog,
                        maps,
                        &path,
                        &mut stage_task,
                        &mut stage_phase,
                        &mut stage_epoch,
                        &mut notice,
                        &mut commands,
                    );
                }
            }
            WorkspaceRequest::ReloadStage => {
                if !guard_dirty(
                    PendingAction::ReloadStage,
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) && let Some(document) = document.as_deref()
                    && let Some(workspace) = workspace.as_deref()
                    && let Some(catalog) = catalog.as_deref()
                    && let Some(assets) = wc4_assets.as_deref()
                {
                    let path = document.stage.path.clone();
                    begin_stage(
                        workspace,
                        catalog,
                        Some(&assets.maps),
                        &path,
                        &mut stage_task,
                        &mut stage_phase,
                        &mut stage_epoch,
                        &mut notice,
                        &mut commands,
                    );
                }
            }
            WorkspaceRequest::ReloadWorkspace => {
                if !guard_dirty(
                    PendingAction::ReloadWorkspace,
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) && let Some(workspace) = workspace.as_deref()
                {
                    begin_workspace(
                        workspace.selected_root.clone(),
                        &settings,
                        &mut workspace_task,
                        &mut phase,
                        &mut epoch,
                        &mut report,
                        &mut commands,
                    );
                }
            }
            WorkspaceRequest::Save => {
                if let (Some(workspace), Some(document)) =
                    (workspace.as_deref(), document.as_deref_mut())
                {
                    match loader::save_document(workspace, &mut *document) {
                        Ok(()) => {
                            info!("场景已保存: {}", document.label());
                        }
                        Err(error) => notice.set("保存失败", error.to_string()),
                    }
                }
            }
            WorkspaceRequest::ConfirmSave => {
                let Some(action) = pending.0.take() else {
                    continue;
                };
                let Some(workspace) = workspace.as_deref() else {
                    pending.0 = Some(action);
                    continue;
                };

                let Some(document) = document.as_deref_mut() else {
                    pending.0 = Some(action);
                    continue;
                };
                match loader::save_document(workspace, &mut *document) {
                    Ok(()) => {
                        deliver(action, &mut dirty_tiles, &mut request_writer);
                    }
                    Err(error) => {
                        pending.0 = Some(action);
                        notice.set("保存失败", error.to_string());
                        commands.insert_resource(DirtyPromptRequested);
                    }
                }
            }
            WorkspaceRequest::ConfirmDiscard => {
                if let Some(action) = pending.0.take() {
                    discard_dirty(document.as_deref_mut(), &mut dirty_tiles);
                    deliver(action, &mut dirty_tiles, &mut request_writer);
                }
            }
            WorkspaceRequest::CancelPending => {
                pending.0 = None;
            }
            WorkspaceRequest::SetLanguage(language) => {
                settings.language = language;
                if let (Some(workspace), Some(catalog), Some(assets)) =
                    (workspace.as_deref(), catalog.as_deref(), wc4_assets.as_deref_mut())
                {
                    let mut warnings = Vec::new();
                    let loaded = assets::load_city_names(
                        workspace,
                        &catalog.languages,
                        &settings.language,
                        &mut warnings,
                    );
                    settings.language = loaded.language;
                    if loaded.loaded {
                        assets.city_names = loaded.names;
                    } else {
                        notice.set(
                            "城市名称表不可用",
                            format!("无法加载语言 {}，已保留现有城市名。", settings.language),
                        );
                    }
                    report.warnings.extend(warnings);
                    commands.insert_resource(CityNamesRevision);
                }
            }
            WorkspaceRequest::SetAtlasQuality(quality) => {
                if !guard_dirty(
                    PendingAction::SetAtlasQuality(quality),
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) {
                    settings.atlas_quality = quality;
                    if let Some(workspace) = workspace.as_deref() {
                        let path = workspace.selected_root.clone();
                        begin_workspace(
                            path,
                            &settings,
                            &mut workspace_task,
                            &mut phase,
                            &mut epoch,
                            &mut report,
                            &mut commands,
                        );
                    }
                }
            }
            WorkspaceRequest::ShowReport => {
                let body = report
                    .errors
                    .iter()
                    .map(|line| format!("错误: {line}"))
                    .chain(report.warnings.iter().map(|line| format!("警告: {line}")))
                    .chain(report.summary.iter().map(|line| format!("信息: {line}")))
                    .collect::<Vec<_>>()
                    .join("\n");
                notice.set(
                    "Workspace 资源报告",
                    if body.is_empty() {
                        "尚未加载工作区或没有可报告的资源".to_owned()
                    } else {
                        body
                    },
                );
            }
            WorkspaceRequest::RequestQuit => {
                if !guard_dirty(
                    PendingAction::Quit,
                    document.as_deref(),
                    &mut pending,
                    &mut notice,
                    &mut commands,
                ) {
                    app_exit.write(AppExit::Success);
                }
            }
            WorkspaceRequest::QuitConfirmed => {
                app_exit.write(AppExit::Success);
            }
        }
    }
}

/// 检查未保存修改并挂起操作。
fn guard_dirty(
    action: PendingAction,
    document: Option<&StageDocument>,
    pending: &mut PendingActionSlot,
    notice: &mut WorkspaceNotice,
    commands: &mut Commands,
) -> bool {
    let dirty = document.is_some_and(StageDocument::dirty);

    if !dirty {
        return false;
    }

    if pending.0.is_some() {
        notice.set("请先处理未保存的修改", "已有等待确认的操作");
        return true;
    }

    pending.0 = Some(action);
    commands.insert_resource(DirtyPromptRequested);
    true
}

/// 丢弃脏标记。
fn discard_dirty(document: Option<&mut StageDocument>, dirty_tiles: &mut DirtyTiles) {
    if let Some(document) = document {
        document.btl_dirty = false;
        document.bin_dirty = false;
    }
    dirty_tiles.clear();
}

/// 提交挂起操作。
fn deliver(
    action: PendingAction,
    dirty_tiles: &mut DirtyTiles,
    requests: &mut MessageWriter<WorkspaceRequest>,
) {
    dirty_tiles.clear();
    requests.write(action.request());
}

/// 标记需要显示脏数据确认对话框。
#[derive(Resource)]
pub(crate) struct DirtyPromptRequested;

/// 开始准备工作区。
#[allow(clippy::too_many_arguments)]
fn begin_workspace(
    path: PathBuf,
    settings: &EditorSettings,
    task_slot: &mut WorkspaceTask,
    phase: &mut WorkspacePhase,
    epoch: &mut WorkspaceEpoch,
    report: &mut WorkspaceReport,
    _commands: &mut Commands,
) {
    epoch.0 = epoch.0.wrapping_add(1);
    *phase = WorkspacePhase::Preparing;
    report.errors.clear();
    report.warnings.clear();
    report.summary.clear();
    info!("开始打开 Workspace: {}", path.display());

    let settings = settings.clone();
    let task = AsyncComputeTaskPool::get()
        .spawn(async move { assets::prepare_workspace(&path, &settings) });
    task_slot.epoch = epoch.0;
    task_slot.task = Some(task);
}

/// 开始准备场景。
#[allow(clippy::too_many_arguments)]
fn begin_stage(
    workspace: &Workspace,
    catalog: &WorkspaceCatalog,
    maps: Option<&MapCatalog>,
    path: &RelPath,
    task_slot: &mut StageTaskSlot,
    phase: &mut StagePhase,
    epoch: &mut StageEpoch,
    notice: &mut WorkspaceNotice,
    _commands: &mut Commands,
) {
    let Some(entry) = catalog.stages.iter().find(|entry| &entry.path == path) else {
        notice.set("无法打开场景", format!("场景不存在: {path}"));
        return;
    };
    if !entry.supported {
        notice
            .set("暂不支持该场景格式", "该 .btl 使用编辑器尚未识别的旧版布局，当前场景保持不变。");
        return;
    }
    let Some(maps) = maps else {
        notice.set("无法打开场景", "Workspace 资源尚未就绪");
        return;
    };

    epoch.0 = epoch.0.wrapping_add(1);
    *phase = StagePhase::Preparing;
    let generation = epoch.0;
    let workspace = workspace.clone();
    let entry = entry.clone();
    let maps = maps.clone();
    let task = AsyncComputeTaskPool::get()
        .spawn(async move { loader::prepare_stage(&workspace, &entry, &maps, generation) });
    task_slot.epoch = generation;
    task_slot.task = Some(task);
}

/// 将命令行场景路径解析为目录项。
fn resolve_requested_stage(
    workspace: &Workspace,
    catalog: &WorkspaceCatalog,
    path: &std::path::Path,
) -> Option<RelPath> {
    let relative = if path.is_absolute() {
        let stripped = path.strip_prefix(&workspace.assets_root).ok()?;
        RelPath::from_path(stripped).ok()?
    } else if let Ok(relative) = RelPath::parse(&path.to_string_lossy()) {
        relative
    } else {
        return None;
    };

    if catalog.stages.iter().any(|entry| entry.path == relative) {
        return Some(relative);
    }

    let file_name = path.file_name()?.to_string_lossy();
    catalog
        .stages
        .iter()
        .find(|entry| {
            entry.path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(&file_name))
        })
        .map(|entry| entry.path.clone())
}

/// 轮询 Workspace 任务。
#[allow(clippy::too_many_arguments)]
fn poll_workspace_task(
    mut task_slot: ResMut<WorkspaceTask>,
    mut phase: ResMut<WorkspacePhase>,
    mut report: ResMut<WorkspaceReport>,
    mut notice: ResMut<WorkspaceNotice>,
    mut settings: ResMut<EditorSettings>,
    mut stage_phase: ResMut<StagePhase>,
    mut stage_epoch: ResMut<StageEpoch>,
    mut dirty_tiles: ResMut<DirtyTiles>,
    mut assets: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut requests: MessageWriter<WorkspaceRequest>,
    workspace: Option<Res<Workspace>>,
    mut auto_open: ResMut<AutoOpen>,
    roots: Query<Entity, With<StageRoot>>,
    epoch: Res<WorkspaceEpoch>,
) {
    let Some(task) = task_slot.task.as_mut() else {
        return;
    };
    let Some(result) = check_ready(task) else {
        return;
    };
    let task_epoch = task_slot.epoch;
    task_slot.task = None;

    if task_epoch != epoch.0 {
        return;
    }

    match result {
        Ok(prepared) => {
            info!("Workspace 准备完成: {} 个场景", prepared.catalog.stages.len());
            let PreparedWorkspace {
                workspace: new_workspace,
                catalog,
                maps,
                city_names,
                terrain,
                plant,
                buildings,
                flags,
                battle,
                city_frames,
                land,
                sea,
                warnings,
                summary,
                language,
            } = prepared;

            let assets_value = build_assets(
                terrain,
                plant,
                buildings,
                flags,
                battle,
                city_frames,
                city_names,
                maps,
                land,
                sea,
                &mut assets,
            );
            let stage = settings.last_stage(&new_workspace.assets_root).filter(|path| {
                catalog.stages.iter().any(|entry| &entry.path == path && entry.supported)
            });
            let requested = auto_open
                .stage
                .take()
                .and_then(|path| resolve_requested_stage(&new_workspace, &catalog, &path));
            let single_stage = catalog.stages.len() == 1;
            let single = catalog.stages.first().map(|entry| entry.path.clone());

            report.errors.clear();
            report.warnings = warnings;
            report.summary = summary.clone();
            settings.remember(
                new_workspace.selected_root.clone(),
                new_workspace.assets_root.clone(),
                new_workspace.name.clone(),
                stage.clone(),
            );
            settings.language = language;

            for root in &roots {
                commands.entity(root).despawn();
            }
            commands.queue(dispose_render);
            commands.queue(dispose_workspace_assets);
            commands.remove_resource::<StageDocument>();
            commands.remove_resource::<Wc4MapSpawned>();
            commands.insert_resource(new_workspace);
            commands.insert_resource(catalog);
            commands.insert_resource(assets_value);
            *phase = WorkspacePhase::Ready;
            *stage_phase = StagePhase::None;
            stage_epoch.0 = stage_epoch.0.wrapping_add(1);
            dirty_tiles.clear();
            commands.insert_resource(SelectedTile::default());

            let next_stage =
                requested.or(stage).or_else(|| single_stage.then_some(single).flatten());
            if let Some(stage) = next_stage {
                requests.write(WorkspaceRequest::OpenStage(stage));
            }
        }
        Err(error) => {
            *phase = if workspace.is_some() {
                WorkspacePhase::Ready
            } else {
                settings.forget_last_workspace();
                WorkspacePhase::Failed
            };
            report.errors.push(error.to_string());
            error!("打开 Workspace 失败: {error}");
            notice.set("打开 Workspace 失败", error.to_string());
        }
    }
}

/// 轮询场景任务。
#[allow(clippy::too_many_arguments)]
fn poll_stage_task(
    mut task_slot: ResMut<StageTaskSlot>,
    mut phase: ResMut<StagePhase>,
    stage_epoch: Res<StageEpoch>,
    mut report: ResMut<WorkspaceReport>,
    mut notice: ResMut<WorkspaceNotice>,
    mut settings: ResMut<EditorSettings>,
    mut dirty_tiles: ResMut<DirtyTiles>,
    mut commands: Commands,
    workspace: Option<Res<Workspace>>,
    roots: Query<Entity, With<StageRoot>>,
) {
    let Some(task) = task_slot.task.as_mut() else {
        return;
    };
    let Some(result) = check_ready(task) else {
        return;
    };
    let epoch = task_slot.epoch;
    task_slot.task = None;

    if epoch != stage_epoch.0 {
        return;
    }

    match result {
        Ok(prepared) => {
            for root in &roots {
                commands.entity(root).despawn();
            }
            let stage_path = prepared.stage.path.clone();
            commands.queue(dispose_render);
            commands.remove_resource::<Wc4MapSpawned>();
            commands.insert_resource(loader::commit_stage(prepared));
            commands.insert_resource(SelectedTile::default());
            dirty_tiles.clear();
            *phase = StagePhase::Ready;
            report.errors.clear();

            if let Some(workspace) = workspace.as_deref() {
                settings.set_last_stage(&workspace.assets_root, Some(stage_path));
            }
        }
        Err(error) => {
            *phase = StagePhase::Failed;
            report.errors.push(error.to_string());
            notice.set("加载场景失败", error.to_string());
            error!("加载场景失败: {error}");
        }
    }
}

/// 将准备结果转换为 Workspace 级资源。
#[allow(clippy::too_many_arguments)]
fn build_assets(
    terrain: assets::PreparedAtlas,
    plant: Option<assets::PreparedAtlas>,
    buildings: Option<assets::PreparedAtlas>,
    flags: Option<assets::PreparedAtlas>,
    battle: Option<assets::PreparedAtlas>,
    city_frames: std::collections::HashMap<crate::wc4::CityKey, crate::wc4::ImageFrame>,
    city_names: crate::wc4::config::CityNames,
    maps: MapCatalog,
    land: Option<assets::PreparedTexture>,
    sea: Option<assets::PreparedTexture>,
    images: &mut Assets<Image>,
) -> Wc4Assets {
    Wc4Assets {
        terrain: convert_atlas(terrain, images),
        plant: plant.map(|atlas| convert_atlas(atlas, images)),
        buildings: buildings.map(|atlas| convert_atlas(atlas, images)),
        flags: flags.map(|atlas| convert_sheet(atlas, images)),
        battle: battle.map(|atlas| convert_sheet(atlas, images)),
        city_frames,
        city_names,
        maps,
        land: land.map(|texture| TextureImage {
            image: images.add(texture.image.image),
            size: texture.image.size,
        }),
        sea: sea.map(|texture| TextureImage {
            image: images.add(texture.image.image),
            size: texture.image.size,
        }),
    }
}

/// 将准备图集转换为运行期图集。
fn convert_atlas(prepared: assets::PreparedAtlas, images: &mut Assets<Image>) -> Atlas {
    Atlas {
        image: images.add(prepared.image.image),
        terrain_frames: prepared.terrain_frames,
        texture_size: prepared.image.size,
    }
}

/// 将准备图集转换为按名称取帧的精灵图集。
fn convert_sheet(prepared: assets::PreparedAtlas, images: &mut Assets<Image>) -> SpriteSheet {
    SpriteSheet {
        image: images.add(prepared.image.image),
        frames: prepared.frames,
    }
}

/// 关闭当前工作区。
#[allow(clippy::too_many_arguments)]
fn close_workspace(
    commands: &mut Commands,
    phase: &mut WorkspacePhase,
    stage_phase: &mut StagePhase,
    epoch: &mut WorkspaceEpoch,
    stage_epoch: &mut StageEpoch,
    settings: &mut EditorSettings,
    dirty_tiles: &mut DirtyTiles,
    report: &mut WorkspaceReport,
    notice: &mut WorkspaceNotice,
    roots: &Query<Entity, With<StageRoot>>,
) {
    epoch.0 = epoch.0.wrapping_add(1);
    stage_epoch.0 = stage_epoch.0.wrapping_add(1);
    *phase = WorkspacePhase::Empty;
    *stage_phase = StagePhase::None;
    settings.forget_last_workspace();
    dirty_tiles.clear();
    report.errors.clear();
    report.warnings.clear();
    report.summary.clear();
    notice.0 = None;
    for root in roots {
        commands.entity(root).despawn();
    }
    commands.queue(dispose_render);
    commands.queue(dispose_workspace_assets);
    commands.remove_resource::<Workspace>();
    commands.remove_resource::<WorkspaceCatalog>();
    commands.remove_resource::<StageDocument>();
    commands.remove_resource::<Wc4MapSpawned>();
    commands.insert_resource(SelectedTile::default());
}

/// 监视当前场景文件的外部变化。
///
/// 干净场景自动重新加载；存在未保存修改时只提示一次，避免覆盖外部修改。
#[allow(clippy::too_many_arguments)]
fn watch_stage_files(
    time: Res<Time>,
    mut watch: ResMut<FileWatch>,
    workspace_phase: Res<WorkspacePhase>,
    phase: Res<StagePhase>,
    document: Option<Res<StageDocument>>,
    workspace: Option<Res<Workspace>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut notice: ResMut<WorkspaceNotice>,
) {
    if !watch.timer.tick(time.delta()).just_finished()
        || *workspace_phase != WorkspacePhase::Ready
        || *phase == StagePhase::Preparing
    {
        return;
    }

    let (Some(document), Some(workspace)) = (document.as_deref(), workspace.as_deref()) else {
        watch.warned = false;
        return;
    };

    let btl_changed = std::fs::metadata(workspace.resolve(document.btl_path()))
        .map(|metadata| !document.btl_stamp.matches(&metadata))
        .unwrap_or(true);
    let bin_changed = !document.embedded_terrain
        && std::fs::metadata(workspace.resolve(document.bin_path()))
            .map(|metadata| !document.bin_stamp.matches(&metadata))
            .unwrap_or(true);

    if !btl_changed && !bin_changed {
        watch.warned = false;
        return;
    }
    if watch.warned {
        return;
    }

    if document.dirty() {
        watch.warned = true;
        notice.set(
            "场景文件已被外部修改",
            "当前场景有未保存修改，且文件已被外部修改。保存会被拒绝；请放弃修改并重新加载，或关闭工作区。",
        );
        return;
    }

    watch.warned = true;
    info!("检测到场景文件被外部修改，自动重新加载: {}", document.label());
    requests.write(WorkspaceRequest::ReloadStage);
}

/// 轮询原生文件夹选择器。
fn poll_folder_picker(
    mut picker: ResMut<FolderPicker>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    let Some(receiver) = picker.receiver.take() else {
        return;
    };
    let result = match receiver.lock() {
        Ok(receiver) => receiver.try_recv(),
        Err(_) => return,
    };

    match result {
        Ok(Some(path)) => {
            requests.write(WorkspaceRequest::Open(path));
        }
        Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {}
        Err(mpsc::TryRecvError::Empty) => {
            picker.receiver = Some(receiver);
        }
    }
}
