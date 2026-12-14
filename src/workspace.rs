//! Workspace 插件、加载状态机与场景切换。

mod assets;
pub(crate) mod catalog;
pub(crate) mod error;
mod layout;
mod loader;
pub(crate) mod rel_path;
mod settings;
pub(crate) mod text;
mod transition;

use std::path::PathBuf;

use bevy::prelude::*;

pub(crate) use assets::PreparedWorkspace;
pub(crate) use catalog::WorkspaceCatalog;
pub(crate) use error::WorkspaceError;
pub(crate) use layout::Workspace;
pub(crate) use loader::PreparedStage;
pub(crate) use rel_path::RelPath;
pub(crate) use settings::{AtlasQuality, EditorSettings, SettingsStore};
pub(crate) use transition::{PendingActionSlot, PromptId};

/// 单个资源文件的读取上限。
pub(crate) const MAX_FILE_SIZE: u64 = 512 * 1024 * 1024;

use crate::ui::EditSession;
use crate::wc4::{
    Wc4Assets,
    document::StageDocument,
    resource::{Atlas, SpriteSheet, TextureImage},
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

/// 已提交的工作区代际。同一路径重新打开也会更换代际。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct WorkspaceEpoch(pub u64);

/// 场景加载代际（与仍在编辑的 StageDocument::epoch 不同）。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct StageEpoch(pub u64);

/// 城市名称表代际。
#[derive(Clone, Copy, Debug, Default, Resource)]
pub(crate) struct CityNamesRevision;

/// Workspace 请求。只有创建弹窗时取得的编号能回答该次询问。
#[derive(Clone, Debug, Message)]
pub(crate) enum WorkspaceRequest {
    PickFolder,
    Open(PathBuf),
    Close,
    OpenStage(RelPath),
    ReloadStage,
    /// 仅重载轮询时观察到且仍然干净的文档。
    ReloadChangedStage(u64),
    ReloadWorkspace,
    Save,
    ConfirmSave(PromptId),
    ConfirmDiscard(PromptId),
    CancelPending(PromptId),
    SetLanguage(String),
    SetAtlasQuality(AtlasQuality),
    ShowReport,
    RequestQuit,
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
            .init_resource::<transition::Operations>()
            .init_resource::<AutoOpen>()
            .init_resource::<FileWatch>()
            .add_message::<WorkspaceRequest>()
            .add_systems(Startup, load_settings)
            .add_systems(Update, (queue_auto_open, watch_stage_files))
            // 先收齐本帧 UI 请求和编辑，再决定是否替换文档；设置持久化只看到提交结果。
            .add_systems(Last, (transition::handle_requests, save_settings).chain());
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

/// 将准备结果转换为 Workspace 级资源。
fn build_assets(prepared: PreparedWorkspace, images: &mut Assets<Image>) -> Wc4Assets {
    Wc4Assets {
        terrain: convert_atlas(prepared.terrain, images),
        plant: prepared.plant.map(|atlas| convert_atlas(atlas, images)),
        buildings: prepared.buildings.map(|atlas| convert_atlas(atlas, images)),
        flags: prepared.flags.map(|atlas| convert_sheet(atlas, images)),
        battle: prepared.battle.map(|atlas| convert_sheet(atlas, images)),
        city_frames: prepared.city_frames,
        city_names: prepared.city_names,
        maps: prepared.maps,
        land: prepared.land.map(|texture| TextureImage {
            image: images.add(texture.image.image),
            size: texture.image.size,
        }),
        sea: prepared.sea.map(|texture| TextureImage {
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

/// 干净场景自动重新加载；未完成的保存由保存反馈指导重试，而不是由元数据推断结果。
#[allow(clippy::too_many_arguments)]
fn watch_stage_files(
    time: Res<Time>,
    mut watch: ResMut<FileWatch>,
    workspace_phase: Res<WorkspacePhase>,
    phase: Res<StagePhase>,
    pending: Res<PendingActionSlot>,
    document: Option<Res<StageDocument>>,
    workspace: Option<Res<Workspace>>,
    session: Option<Res<EditSession>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut notice: ResMut<WorkspaceNotice>,
) {
    if !watch.timer.tick(time.delta()).just_finished()
        || *workspace_phase != WorkspacePhase::Ready
        || *phase == StagePhase::Preparing
        || pending.prompt().is_some()
    {
        return;
    }

    let (Some(document), Some(workspace)) = (document.as_deref(), workspace.as_deref()) else {
        watch.warned = false;
        return;
    };
    if document.has_unverified()
        || session.is_some_and(|session| session.active() || session.blocked())
    {
        return;
    }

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

    watch.warned = true;
    if document.dirty() {
        notice.set(
            "场景文件状态已变化",
            "当前场景有未保存修改。请核对磁盘文件；保存时会检查内容是否冲突。",
        );
        return;
    }

    info!("检测到场景文件被外部修改，自动重新加载: {}", document.label());
    requests.write(WorkspaceRequest::ReloadChangedStage(document.epoch));
}
