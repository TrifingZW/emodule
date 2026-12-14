//! Workspace 欢迎页、场景浏览器与确认对话框。

use bevy::{
    feathers::{
        controls::{
            ButtonVariant, FeathersButton, FeathersDialog, FeathersDialogBody, FeathersDialogClose,
            FeathersDialogFooter, FeathersDialogHeader, FeathersFloatingDialog, FeathersTextInput,
            FeathersTextInputContainer,
        },
        display::{caption, label_dim},
        theme::{ThemeBackgroundColor, ThemeBorderColor},
        tokens,
    },
    input_focus::InputFocus,
    prelude::*,
    text::EditableText,
    ui::{InteractionDisabled, Overflow, OverflowAxis},
    ui_widgets::{Activate, RequestClose, ScrollArea},
    window::{FileDragAndDrop, WindowCloseRequested},
};

use crate::{
    wc4::StageDocument,
    workspace::{
        AtlasQuality, EditorSettings, PendingActionSlot, PromptId, RelPath, StagePhase, Workspace,
        WorkspaceCatalog, WorkspaceEpoch, WorkspaceNotice, WorkspacePhase, WorkspaceRequest,
    },
};

use super::{
    ACCENT, BORDER_RADIUS, BORDER_WIDTH, CONTROL_GAP, INK, LINE, MUTED, SPACE_LG, SPACE_MD,
    SPACE_SM, SURFACE, VIEWPORT_CLEAR_COLOR, WelcomeViewportDesk,
    inspector::EditSession,
    menu::{EditGate, HistoryCommand},
    ui_text,
};

/// 欢迎/加载遮罩根节点。
#[derive(Component, Clone, Default)]
pub(crate) struct WelcomeOverlay;

/// 欢迎页标题。
#[derive(Component, Clone, Default)]
pub(crate) struct WelcomeTitle;

/// 欢迎页说明。
#[derive(Component, Clone, Default)]
pub(crate) struct WelcomeHint;

/// 欢迎页按钮容器。
#[derive(Component, Clone, Default)]
pub(crate) struct WelcomeActions;

/// 场景浏览器对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowser {
    page: usize,
    pages: usize,
    supported_only: bool,
}

/// 每次只创建一页场景行，搜索仍覆盖整个目录。
const STAGES_PER_PAGE: usize = 20;

/// 场景浏览器搜索框。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserSearch;

/// 场景浏览器列表容器。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserList;

/// 场景浏览器计数文本。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserCount;

/// 分页和筛选操作。
#[derive(Clone, Copy, Default)]
enum StageBrowserCommand {
    #[default]
    Previous,
    Next,
    ToggleSupported,
}

/// 将目录操作关联到按钮实体。
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct StageBrowserAction(StageBrowserCommand);

/// 最近工作区列表已填充标记。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentFilled;

/// 场景浏览器的场景选择行。
#[derive(Component, Clone)]
struct StageChoice {
    path: RelPath,
}

/// 最近工作区对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentWorkspaceDialog;

/// 最近工作区选择行。
#[derive(Component, Clone)]
struct RecentChoice(std::path::PathBuf);

/// 脏数据确认对话框。
#[derive(Component, Clone)]
pub(crate) struct DirtyDialog(PromptId);

/// 提示对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct NoticeDialog;

/// 标记会阻塞其它模态界面的对话框。
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct ModalDialog;

/// 工作区首页与加载页共用的全幅表面。
pub(super) fn welcome_overlay() -> impl Scene {
    bsn! {
        Node {
            position_type: PositionType::Absolute,
            left: px(0), right: px(0), top: px(0), bottom: px(0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            overflow: Overflow { x: OverflowAxis::Clip, y: OverflowAxis::Scroll },
            padding: px(28),
        }
        ScrollArea
        BackgroundColor(VIEWPORT_CLEAR_COLOR)
        WelcomeOverlay
        Children [
            Node {
                width: percent(100),
                max_width: px(760),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                margin: UiRect::vertical(Val::Auto),
                row_gap: px(20),
            }
            Children [
                @ui_text("EMODULE  /  世界征服者 4", 14.0, ACCENT)
                --
                @ui_text("打开 MOD 工作区", 34.0, INK)
                WelcomeTitle
                --
                @ui_text("将解包后的 APK 根目录或 assets 目录拖到此处。", 16.0, MUTED)
                WelcomeHint
                --
                Node {
                    width: percent(100),
                    border: UiRect::top(px(1)),
                    border_radius: BorderRadius::all(px(BORDER_RADIUS)),
                    padding: px(16),
                    column_gap: px(CONTROL_GAP),
                    row_gap: px(SPACE_LG),
                    flex_wrap: FlexWrap::Wrap,
                }
                BackgroundColor(SURFACE)
                BorderColor::all(LINE)
                WelcomeActions
            ]
        ]
    }
}

/// 请求打开文件夹选择器。
pub(crate) fn request_open_workspace(
    _: On<Activate>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    requests.write(WorkspaceRequest::PickFolder);
}

/// 请求打开场景浏览器。
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_open_stage_browser(
    _: On<Activate>,
    phase: Res<WorkspacePhase>,
    catalog: Option<Res<WorkspaceCatalog>>,
    pending: Res<PendingActionSlot>,
    blocking: Query<(), With<ModalDialog>>,
    mut focus: ResMut<InputFocus>,
    mut command: Commands,
    mut notice: ResMut<WorkspaceNotice>,
) {
    if *phase != WorkspacePhase::Ready || catalog.is_none() {
        notice.set("尚未打开工作区", "请先打开工作区并等待资源加载完成");
        return;
    }
    if pending.prompt().is_some() || !blocking.is_empty() {
        return;
    }

    focus.clear();
    spawn_stage_browser(&mut command);
}

/// 请求打开最近工作区对话框。
pub(crate) fn request_open_recent(
    _: On<Activate>,
    blocking: Query<(), With<ModalDialog>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    if !blocking.is_empty() {
        return;
    }

    focus.clear();
    spawn_recent_dialog(&mut commands);
}

/// 首页的显示状态；场景切换失败时可返回尚未替换的文档。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WelcomeView {
    Empty,
    Scanning,
    Loading,
    WorkspaceFailed,
    StageFailed,
    ChooseStage,
    Desk,
}

impl WelcomeView {
    /// 将加载状态和旧文档的可用性映射为页面。
    fn resolve(workspace: WorkspacePhase, stage: StagePhase, has_document: bool) -> Self {
        match (workspace, stage, has_document) {
            (WorkspacePhase::Preparing, _, _) => Self::Scanning,
            (WorkspacePhase::Empty, _, _) => Self::Empty,
            (WorkspacePhase::Failed, _, _) => Self::WorkspaceFailed,
            (_, StagePhase::Preparing, _) => Self::Loading,
            (_, _, true) => Self::Desk,
            (_, StagePhase::Failed, false) => Self::StageFailed,
            _ => Self::ChooseStage,
        }
    }
}

/// 同步首页与编辑台；只在页面、目录或最近记录可用性变化时重建入口。
pub(crate) fn sync_welcome_overlay(
    phase: Res<WorkspacePhase>,
    stage_phase: Res<StagePhase>,
    document: Option<Res<StageDocument>>,
    workspace: Option<Res<Workspace>>,
    catalog: Option<Res<WorkspaceCatalog>>,
    settings: Res<EditorSettings>,
    mut overlay: Single<
        (&mut Node, &mut Visibility),
        (With<WelcomeOverlay>, Without<WelcomeViewportDesk>),
    >,
    mut desk: Single<&mut Visibility, With<WelcomeViewportDesk>>,
    mut title: Single<&mut Text, (With<WelcomeTitle>, Without<WelcomeHint>)>,
    mut hint: Single<&mut Text, With<WelcomeHint>>,
    actions: Single<Entity, With<WelcomeActions>>,
    mut previous: Local<Option<(WelcomeView, bool)>>,
    mut commands: Commands,
) {
    let view = WelcomeView::resolve(*phase, *stage_phase, document.is_some());
    let has_recent = !settings.workspaces.is_empty();
    if *previous == Some((view, has_recent))
        && !workspace.as_ref().is_some_and(|value| value.is_changed())
        && !catalog.as_ref().is_some_and(|value| value.is_changed())
    {
        return;
    }
    *previous = Some((view, has_recent));

    let editing = view == WelcomeView::Desk;
    overlay.0.display = if editing {
        Display::None
    } else {
        Display::Flex
    };
    *overlay.1 = if editing {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    **desk = if editing {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if editing {
        return;
    }

    let (heading, description) = match view {
        WelcomeView::Empty => {
            ("打开 MOD 工作区", "可选择或拖入解包后的 APK 根目录、assets 目录。".to_owned())
        }
        WelcomeView::Scanning => ("正在打开工作区", "正在扫描 MOD 资源。".to_owned()),
        WelcomeView::Loading => ("正在加载场景", "正在读取场景和地形。".to_owned()),
        WelcomeView::WorkspaceFailed => {
            ("工作区不可用", "请选择其他目录，或查看资源报告。".to_owned())
        }
        WelcomeView::ChooseStage | WelcomeView::StageFailed => {
            let heading = if view == WelcomeView::StageFailed {
                "场景未能打开"
            } else {
                "选择要打开的场景"
            };
            let name = workspace.as_deref().map_or("工作区", |value| value.name.as_str());
            let count = catalog
                .as_deref()
                .map_or(0, |value| value.stages.iter().filter(|entry| entry.supported).count());
            (heading, format!("{name} · {count} 个可打开的场景"))
        }
        WelcomeView::Desk => return,
    };
    title.0 = heading.to_owned();
    hint.0 = description;

    let actions = *actions;
    commands.entity(actions).despawn_related::<Children>();
    if matches!(view, WelcomeView::Scanning | WelcomeView::Loading) {
        commands.spawn_scene(bsn! { @ui_text("处理中…", 14.0, ACCENT) }).insert(ChildOf(actions));
        return;
    }
    let can_browse = matches!(view, WelcomeView::ChooseStage | WelcomeView::StageFailed);
    if can_browse && catalog.is_some() {
        commands
            .spawn_scene(bsn! {
                @FeathersButton {
                    @variant: ButtonVariant::Primary,
                    @caption: bsn! { @caption("场景目录") },
                }
                on(request_open_stage_browser)
            })
            .insert(ChildOf(actions));
    }
    commands.spawn_scene(bsn! {
        @FeathersButton {
            @variant: { if can_browse { ButtonVariant::Normal } else { ButtonVariant::Primary } },
            @caption: bsn! { @caption("选择文件夹…") },
        }
        on(request_open_workspace)
    }).insert(ChildOf(actions));
    if has_recent {
        commands
            .spawn_scene(bsn! {
                @FeathersButton { @caption: bsn! { @caption("最近工作区") } }
                on(request_open_recent)
            })
            .insert(ChildOf(actions));
    }
    if can_browse || view == WelcomeView::WorkspaceFailed {
        commands
            .spawn_scene(bsn! {
                @FeathersButton { @caption: bsn! { @caption("资源报告") } }
                on(request_report)
            })
            .insert(ChildOf(actions));
    }
}

/// 构建场景浏览器。
fn spawn_stage_browser(commands: &mut Commands) {
    commands.spawn_scene(bsn! {
        @FeathersDialog {
            @width: px(560),
            @contents: bsn_list! {
                @FeathersDialogHeader
                Children [
                    @caption("场景目录")
                    --
                    @FeathersDialogClose
                ]
                --
                @FeathersDialogBody
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(SPACE_SM),
                    min_height: px(0),
                }
                Children [
                    @label_dim("按场景名称、路径或目录搜索")
                    --
                    @FeathersTextInputContainer
                    Node {
                        flex_grow: 0.0,
                    }
                    Children [
                        @FeathersTextInput
                        StageBrowserSearch
                    ]
                    --
                    @label_dim("")
                    StageBrowserCount
                    --
                    Node {
                        height: px(340),
                        max_height: vh(46),
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow {
                            x: OverflowAxis::Clip,
                            y: OverflowAxis::Scroll,
                        },
                    }
                    ScrollArea
                    StageBrowserScroll
                    Children [
                        Node {
                            display: Display::Flex,
                            flex_direction: FlexDirection::Column,
                            width: percent(100),
                        }
                        StageBrowserList
                    ]
                ]
                --
                @FeathersDialogFooter
                Node { flex_wrap: FlexWrap::Wrap, row_gap: px(SPACE_SM) }
                Children [
                    @browser_action("仅兼容 / 全部", StageBrowserCommand::ToggleSupported)
                    --
                    @browser_action("上一页", StageBrowserCommand::Previous)
                    --
                    @browser_action("下一页", StageBrowserCommand::Next)
                    --
                    @FeathersButton {
                        @caption: bsn! { @caption("关闭") },
                    }
                    on(close_stage_browser)
                ]
            }
        }
        on(close_dialog)
        StageBrowser::default()
        ModalDialog
    });
}

/// 标记目录中可滚动的区域，翻页后恢复到顶端。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserScroll;

/// 创建可使用键盘激活的目录命令。
fn browser_action(label: &'static str, action: StageBrowserCommand) -> impl Scene {
    bsn! {
        @FeathersButton { @caption: bsn! { @caption(label) } }
        StageBrowserAction(action)
        on(change_browser_page)
    }
}

/// 更新目录筛选或页码；页码由当前搜索结果校正。
fn change_browser_page(
    activate: On<Activate>,
    actions: Query<&StageBrowserAction>,
    mut browser: Single<&mut StageBrowser>,
) {
    match actions.get(activate.event_target()).map(|value| value.0) {
        Ok(StageBrowserCommand::Previous) if browser.page > 0 => browser.page -= 1,
        Ok(StageBrowserCommand::Next) if browser.page + 1 < browser.pages => browser.page += 1,
        Ok(StageBrowserCommand::ToggleSupported) => {
            browser.supported_only = !browser.supported_only;
            browser.page = 0;
        }
        _ => {}
    }
}

/// 搜索整个目录，保留目录的自然顺序，并只返回指定页的条目。
fn stage_page<'a>(
    stages: &'a [crate::workspace::catalog::StageEntry],
    filter: &str,
    supported_only: bool,
    page: usize,
) -> (Vec<&'a crate::workspace::catalog::StageEntry>, usize, usize, usize) {
    let filter = filter.trim().replace('\\', "/").to_lowercase();
    let matches = stages
        .iter()
        .filter(|entry| {
            (!supported_only || entry.supported)
                && (filter.is_empty()
                    || entry.name.to_lowercase().contains(&filter)
                    || entry.category.to_lowercase().contains(&filter)
                    || entry.path.display().to_lowercase().contains(&filter))
        })
        .collect::<Vec<_>>();
    let total = matches.len();
    let pages = total.div_ceil(STAGES_PER_PAGE).max(1);
    let page = page.min(pages - 1);
    let rows = matches.into_iter().skip(page * STAGES_PER_PAGE).take(STAGES_PER_PAGE).collect();
    (rows, total, page, pages)
}

/// 搜索、筛选或翻页时统一更新场景列表与总数。
pub(crate) fn sync_stage_browser(
    search: Single<Ref<EditableText>, With<StageBrowserSearch>>,
    catalog: Option<Res<WorkspaceCatalog>>,
    document: Option<Res<StageDocument>>,
    list: Single<Entity, With<StageBrowserList>>,
    mut browser: Single<&mut StageBrowser>,
    mut count: Single<&mut Text, With<StageBrowserCount>>,
    mut scroll: Single<&mut ScrollPosition, With<StageBrowserScroll>>,
    controls: Query<(Entity, &StageBrowserAction, Has<InteractionDisabled>)>,
    mut last_document: Local<Option<u64>>,
    mut commands: Commands,
) {
    let Some(catalog) = catalog else {
        return;
    };
    let revision = document.as_deref().map(|document| document.epoch);
    let document_changed = *last_document != revision;
    *last_document = revision;
    if !search.is_changed() && !browser.is_changed() && !catalog.is_changed() && !document_changed {
        return;
    }
    let requested = if search.is_changed() {
        0
    } else {
        browser.page
    };
    let (rows, total, page, pages) =
        stage_page(&catalog.stages, &search.value().to_string(), browser.supported_only, requested);
    let state = browser.bypass_change_detection();
    state.page = page;
    state.pages = pages;
    for (entity, action, was_disabled) in &controls {
        let disabled = match action.0 {
            StageBrowserCommand::Previous => page == 0,
            StageBrowserCommand::Next => page + 1 == pages,
            StageBrowserCommand::ToggleSupported => catalog.stages.is_empty(),
        };
        match (disabled, was_disabled) {
            (true, false) => {
                commands.entity(entity).try_insert(InteractionDisabled);
            }
            (false, true) => {
                commands.entity(entity).try_remove::<InteractionDisabled>();
            }
            _ => {}
        }
    }
    **scroll = ScrollPosition::default();
    let scope = if browser.supported_only {
        "仅兼容"
    } else {
        "全部"
    };
    count.0 = format!(
        "{scope}  ·  {total} / {} 个场景  ·  第 {} / {pages} 页",
        catalog.stages.len(),
        page + 1
    );
    commands.entity(*list).despawn_related::<Children>();
    if rows.is_empty() {
        let message = if catalog.stages.is_empty() {
            "目录中没有场景"
        } else {
            "没有匹配场景，请调整搜索或筛选条件"
        };
        commands.spawn_scene(ui_text(message, 14.0, MUTED)).insert(ChildOf(*list));
        return;
    }
    for entry in rows {
        let mut label = entry.path.display();
        if let Some(header) = entry.header {
            label.push_str(&format!(
                "  ·  {}×{}  ·  v{} / 地图 {}",
                header.width, header.height, header.version, header.map_index
            ));
        }
        label.push_str(&format!("  ·  {} KiB", entry.size.div_ceil(1024)));
        let current =
            document.as_deref().is_some_and(|document| document.btl_path() == &entry.path);
        if current {
            label.push_str("  ·  当前场景");
        } else if !entry.supported {
            label.push_str("  ·  格式暂不支持");
        }
        if entry.supported && !current {
            commands.spawn_scene(bsn! {
                @FeathersButton { @caption: bsn! { @caption(label) } }
                Node { min_height: px(32), min_width: px(0), overflow: Overflow::clip(), justify_content: JustifyContent::Start }
                on(choose_stage)
            }).insert((StageChoice { path: entry.path.clone() }, ChildOf(*list)));
        } else {
            commands
                .spawn_scene(ui_text(
                    label,
                    14.0,
                    if current {
                        ACCENT
                    } else {
                        MUTED
                    },
                ))
                .insert(ChildOf(*list));
        }
    }
}

/// 关闭场景浏览器。
fn close_stage_browser(
    _: On<Activate>,
    browsers: Query<Entity, With<StageBrowser>>,
    mut commands: Commands,
) {
    for browser in &browsers {
        commands.entity(browser).try_despawn();
    }
}

/// 选择场景。
fn choose_stage(
    activate: On<Activate>,
    choices: Query<&StageChoice>,
    browsers: Query<Entity, With<StageBrowser>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let Ok(choice) = choices.get(activate.event_target()) else {
        return;
    };
    requests.write(WorkspaceRequest::OpenStage(choice.path.clone()));
    for browser in &browsers {
        commands.entity(browser).try_despawn();
    }
}

/// 构建最近工作区对话框。
fn spawn_recent_dialog(commands: &mut Commands) {
    commands.spawn_scene(bsn! {
        @FeathersFloatingDialog {
            @title: {"最近工作区".to_owned()},
            @width: px(560),
            @contents: bsn_list! {
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(SPACE_SM),
                    max_height: vh(60),
                    overflow: Overflow { x: OverflowAxis::Clip, y: OverflowAxis::Scroll },
                }
                ScrollArea
                Children [
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        width: percent(100),
                        flex_shrink: 0.0,
                        row_gap: px(SPACE_SM),
                    }
                    RecentListMarker
                ]
            }
        }
        on(close_dialog)
        RecentWorkspaceDialog
        ModalDialog
    });
}

/// 最近工作区对话框出现后填充列表。
pub(crate) fn populate_recent_dialog(
    dialogs: Query<Entity, (With<RecentWorkspaceDialog>, Without<RecentFilled>)>,
    lists: Query<Entity, With<RecentListMarker>>,
    settings: Res<EditorSettings>,
    mut commands: Commands,
) {
    let (Ok(dialog), Ok(list)) = (dialogs.single(), lists.single()) else {
        return;
    };

    if settings.workspaces.is_empty() {
        commands.spawn_scene(ui_text("暂无最近工作区", 14.0, MUTED)).insert(ChildOf(list));
    }
    for record in &settings.workspaces {
        let path = record.path.display();
        if !record.path.is_dir() {
            let label = format!("{} · 目录不可用\n{path}", record.name);
            commands.spawn_scene(ui_text(label, 14.0, MUTED)).insert(ChildOf(list));
            continue;
        }
        let label = format!("{}\n{path}", record.name);
        commands.spawn_scene(bsn! {
            @FeathersButton { @caption: bsn! { @caption(label) } }
            Node { min_width: px(0), min_height: px(34), justify_content: JustifyContent::Start }
            on(choose_recent)
        }).insert((RecentChoice(record.path.clone()), ChildOf(list)));
    }
    commands.entity(dialog).insert(RecentFilled);
}

/// 最近工作区列表容器标记。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentListMarker;

/// 选择最近工作区。
fn choose_recent(
    activate: On<Activate>,
    choices: Query<&RecentChoice>,
    dialogs: Query<Entity, With<RecentWorkspaceDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let Ok(choice) = choices.get(activate.event_target()) else {
        return;
    };
    requests.write(WorkspaceRequest::Open(choice.0.clone()));
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}

/// 同步脏数据确认对话框。
pub(crate) fn sync_dirty_dialog(
    pending: Res<PendingActionSlot>,
    document: Option<Res<StageDocument>>,
    dialogs: Query<(Entity, &DirtyDialog)>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    let prompt = pending.prompt();
    let mut exists = false;
    for (entity, dialog) in &dialogs {
        if Some(dialog.0) == prompt {
            exists = true;
        } else {
            commands.entity(entity).try_despawn();
        }
    }
    let Some(id) = prompt.filter(|_| !exists) else {
        return;
    };
    let save_only = pending.save_only();
    let title = if save_only {
        "保存共享地形"
    } else {
        "未保存的修改"
    };
    let save_label = if save_only {
        "保存"
    } else {
        "保存并继续"
    };
    let discard_display = if save_only {
        Display::None
    } else {
        Display::Flex
    };
    let mut message = document
        .as_deref()
        .and_then(StageDocument::save_feedback)
        .unwrap_or(if save_only {
            "请确认写入范围。"
        } else {
            "保存后继续、放弃修改，或取消当前操作。"
        })
        .to_owned();
    if let Some(shared) = document.as_deref().and_then(StageDocument::shared_terrain_notice) {
        message.push('\n');
        message.push_str(&shared);
    }

    focus.clear();
    commands
        .spawn_scene(bsn! {
            @FeathersDialog {
                @width: px(440),
                @contents: bsn_list! {
                    @FeathersDialogHeader
                    Children [
                        @caption({title})
                        --
                        @FeathersDialogClose
                    ]
                    --
                    @FeathersDialogBody
                    Children [
                        @caption("当前场景有未保存的修改。")
                        --
                        @label_dim({message})
                    ]
                    --
                    @FeathersDialogFooter
                    Children [
                        @FeathersButton {
                            @caption: bsn! { @caption("取消") },
                        }
                        on(cancel_pending_button)
                        --
                        Node { display: discard_display }
                        Children [
                            @FeathersButton {
                                @variant: ButtonVariant::Normal,
                                @caption: bsn! { @caption("放弃修改") },
                            }
                            on(confirm_discard)
                        ]
                        --
                        @FeathersButton {
                            @variant: ButtonVariant::Primary,
                            @caption: bsn! { @caption({save_label}) },
                        }
                        on(confirm_save)
                    ]
                }
            }
            ModalDialog
            on(cancel_pending)
        })
        .insert(DirtyDialog(id));
}

/// 从实际触发按钮所属的弹窗读取确认编号。
fn dirty_prompt_id(
    mut entity: Entity,
    dialogs: &Query<&DirtyDialog>,
    parents: &Query<&ChildOf>,
) -> Option<PromptId> {
    loop {
        if let Ok(dialog) = dialogs.get(entity) {
            return Some(dialog.0);
        }
        entity = parents.get(entity).ok()?.parent();
    }
}

/// 保存并继续。
fn confirm_save(
    activate: On<Activate>,
    dialogs: Query<&DirtyDialog>,
    parents: Query<&ChildOf>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if let Some(id) = dirty_prompt_id(activate.event_target(), &dialogs, &parents) {
        requests.write(WorkspaceRequest::ConfirmSave(id));
    }
}

/// 放弃修改并继续。
fn confirm_discard(
    activate: On<Activate>,
    dialogs: Query<&DirtyDialog>,
    parents: Query<&ChildOf>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if let Some(id) = dirty_prompt_id(activate.event_target(), &dialogs, &parents) {
        requests.write(WorkspaceRequest::ConfirmDiscard(id));
    }
}

/// 通过关闭按钮或 Esc 取消当前弹窗的请求。
fn cancel_pending(
    close: On<RequestClose>,
    dialogs: Query<&DirtyDialog>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if let Ok(dialog) = dialogs.get(close.event_target()) {
        requests.write(WorkspaceRequest::CancelPending(dialog.0));
    }
}

/// 通过确认框的取消按钮取消对应请求。
fn cancel_pending_button(
    activate: On<Activate>,
    dialogs: Query<&DirtyDialog>,
    parents: Query<&ChildOf>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if let Some(id) = dirty_prompt_id(activate.event_target(), &dialogs, &parents) {
        requests.write(WorkspaceRequest::CancelPending(id));
    }
}

/// 同步提示对话框。
pub(crate) fn sync_notice_dialog(
    mut notice: ResMut<WorkspaceNotice>,
    dialogs: Query<(), With<NoticeDialog>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    let Some(notice_value) = notice.0.clone() else {
        return;
    };
    if !dialogs.is_empty() {
        return;
    }
    notice.0 = None;

    focus.clear();
    commands.spawn_scene(bsn! {
        @FeathersFloatingDialog {
            @title: {notice_value.title.clone()},
            @width: px(560),
            @contents: bsn_list! {
                Node {
                    max_height: px(420),
                    overflow: Overflow {
                        x: OverflowAxis::Clip,
                        y: OverflowAxis::Scroll,
                    },
                }
                ScrollArea
                Children [
                    @label_dim({notice_value.body.clone()})
                ]
            }
        }
        on(close_dialog)
        NoticeDialog
        ModalDialog
    });
}

/// 关闭对话框。
fn close_dialog(close: On<RequestClose>, mut commands: Commands) {
    commands.entity(close.event_target()).try_despawn();
}

/// 把操作系统窗口关闭请求转换为带脏检查的退出请求。
pub(crate) fn handle_window_close(
    mut events: MessageReader<WindowCloseRequested>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if events.read().next().is_some() {
        requests.write(WorkspaceRequest::RequestQuit);
    }
}

/// 工作区切换时关闭旧的资源选择对话框。
pub(crate) fn close_dialogs_on_workspace_change(
    epoch: Res<WorkspaceEpoch>,
    mut last_epoch: Local<u64>,
    browsers: Query<Entity, With<StageBrowser>>,
    recents: Query<Entity, With<RecentWorkspaceDialog>>,
    languages: Query<Entity, With<LanguageDialog>>,
    qualities: Query<Entity, With<QualityDialog>>,
    mut commands: Commands,
) {
    if epoch.0 == *last_epoch {
        return;
    }
    *last_epoch = epoch.0;

    for entity in
        browsers.iter().chain(recents.iter()).chain(languages.iter()).chain(qualities.iter())
    {
        commands.entity(entity).try_despawn();
    }
}

/// macOS 使用 Command，其余桌面平台使用 Control。
fn primary_modifier(keys: &ButtonInput<KeyCode>) -> bool {
    if cfg!(target_os = "macos") {
        keys.pressed(KeyCode::SuperLeft) || keys.pressed(KeyCode::SuperRight)
    } else {
        keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight)
    }
}

/// 文本控件及其子控件保留自己的撤销和重做。
fn text_focused(
    focus: &InputFocus,
    text_inputs: &Query<(), With<EditableText>>,
    parents: &Query<&ChildOf>,
) -> bool {
    focus.get().is_some_and(|entity| {
        text_inputs.contains(entity)
            || parents.iter_ancestors(entity).any(|parent| text_inputs.contains(parent))
    })
}

/// 只识别平台约定的文档快捷键，不截获 Alt 组合键。
fn history_shortcut(keys: &ButtonInput<KeyCode>, in_text: bool) -> Option<HistoryCommand> {
    if in_text
        || !primary_modifier(keys)
        || keys.pressed(KeyCode::AltLeft)
        || keys.pressed(KeyCode::AltRight)
    {
        return None;
    }
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if keys.just_pressed(KeyCode::KeyZ) {
        return Some(if shift {
            HistoryCommand::Redo
        } else {
            HistoryCommand::Undo
        });
    }
    (cfg!(target_os = "windows") && !shift && keys.just_pressed(KeyCode::KeyY))
        .then_some(HistoryCommand::Redo)
}

/// 处理工作区及文档快捷键；保存请求仍在 Last 收尾后执行。
#[allow(clippy::too_many_arguments)]
pub(crate) fn workspace_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    text_inputs: Query<(), With<EditableText>>,
    parents: Query<&ChildOf>,
    phase: Res<WorkspacePhase>,
    catalog: Option<Res<WorkspaceCatalog>>,
    document: Option<Res<StageDocument>>,
    gate: EditGate,
    mut session: ResMut<EditSession>,
    mut commands: Commands,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if gate.modal() {
        return;
    }

    let primary = primary_modifier(&keys);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let in_text = text_focused(&focus, &text_inputs, &parents);
    // 非法草稿必须修正或取消后才能保存、关闭或切换到其他场景。
    let blocked = session.blocked();
    if let Some(command) = history_shortcut(&keys, in_text) {
        command.request(&gate, &mut session, document.as_deref());
    }

    if !blocked && primary && keys.just_pressed(KeyCode::KeyO) {
        if shift {
            if *phase == WorkspacePhase::Ready && catalog.is_some() {
                spawn_stage_browser(&mut commands);
            }
        } else {
            requests.write(WorkspaceRequest::PickFolder);
        }
    }
    if !blocked && primary && keys.just_pressed(KeyCode::KeyS) {
        requests.write(WorkspaceRequest::Save);
    }
    if !blocked && primary && keys.just_pressed(KeyCode::KeyW) {
        requests.write(WorkspaceRequest::Close);
    }
    if !blocked && keys.just_pressed(KeyCode::F5) {
        requests.write(WorkspaceRequest::ReloadStage);
    }

    // 文本编辑时方向键由输入框处理，不切换场景。
    if !blocked
        && !in_text
        && (keys.just_pressed(KeyCode::PageDown) || keys.just_pressed(KeyCode::PageUp))
        && let (Some(catalog), Some(document)) = (catalog.as_deref(), document.as_deref())
    {
        let current = catalog.stages.iter().position(|entry| entry.path == document.stage.path);
        let direction = if keys.just_pressed(KeyCode::PageDown) {
            1
        } else {
            usize::MAX
        };
        let next = current.and_then(|current| {
            if direction == usize::MAX {
                catalog.stages[..current].iter().rev().find(|entry| entry.supported)
            } else {
                catalog.stages[current + 1..].iter().find(|entry| entry.supported)
            }
        });
        if let Some(entry) = next {
            requests.write(WorkspaceRequest::OpenStage(entry.path.clone()));
        }
    }
}

/// 处理拖入窗口的目录。
pub(crate) fn handle_file_drop(
    mut drops: MessageReader<FileDragAndDrop>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut notice: ResMut<WorkspaceNotice>,
) {
    for drop in drops.read() {
        let FileDragAndDrop::DroppedFile {
            path_buf,
            ..
        } = drop
        else {
            continue;
        };

        if path_buf.is_dir() {
            requests.write(WorkspaceRequest::Open(path_buf.clone()));
        } else {
            notice.set("无法打开", "请拖入解包 APK 根目录或 assets 目录");
        }
    }
}

/// 更新窗口标题。
pub(crate) fn update_window_title(
    workspace: Option<Res<Workspace>>,
    document: Option<Res<StageDocument>>,
    mut window: Single<&mut Window>,
) {
    let title = match (workspace.as_deref(), document.as_deref()) {
        (Some(workspace), Some(document)) => {
            format!("EModule — {} — {}", workspace.name, document.label())
        }
        (Some(workspace), None) => format!("EModule — {}", workspace.name),
        _ => "EModule".to_owned(),
    };

    if window.title != title {
        window.title = title;
    }
}

/// 请求退出。
pub(crate) fn request_quit(_: On<Activate>, mut requests: MessageWriter<WorkspaceRequest>) {
    requests.write(WorkspaceRequest::RequestQuit);
}

/// 请求保存。
pub(crate) fn request_save(_: On<Activate>, mut requests: MessageWriter<WorkspaceRequest>) {
    requests.write(WorkspaceRequest::Save);
}

/// 请求重载场景。
pub(crate) fn request_reload_stage(_: On<Activate>, mut requests: MessageWriter<WorkspaceRequest>) {
    requests.write(WorkspaceRequest::ReloadStage);
}

/// 请求重载工作区。
pub(crate) fn request_reload_workspace(
    _: On<Activate>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    requests.write(WorkspaceRequest::ReloadWorkspace);
}

/// 请求关闭工作区。
pub(crate) fn request_close_workspace(
    _: On<Activate>,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    requests.write(WorkspaceRequest::Close);
}

/// 请求显示资源报告。
pub(crate) fn request_report(_: On<Activate>, mut requests: MessageWriter<WorkspaceRequest>) {
    requests.write(WorkspaceRequest::ShowReport);
}

/// 当前语言对话框。
#[derive(Component)]
pub(crate) struct LanguageDialog;

/// 当前画质对话框。
#[derive(Component)]
pub(crate) struct QualityDialog;

/// 打开文本语言选择对话框。
pub(crate) fn request_language_dialog(
    _: On<Activate>,
    phase: Res<WorkspacePhase>,
    catalog: Option<Res<WorkspaceCatalog>>,
    settings: Res<EditorSettings>,
    blocking: Query<(), With<ModalDialog>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    if !blocking.is_empty() {
        return;
    }
    if *phase != WorkspacePhase::Ready {
        return;
    }
    let Some(catalog) = catalog else {
        return;
    };

    focus.clear();
    let mut choices = catalog
        .languages
        .iter()
        .map(|language| {
            let label = format!(
                "{}{}",
                language,
                if *language == settings.language {
                    "  ✓"
                } else {
                    ""
                }
            );
            let text = commands
                .spawn((
                    Text::new(label),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(14.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .id();
            let row = commands
                .spawn((
                    Node {
                        min_height: px(28),
                        display: Display::Flex,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(px(SPACE_SM)),
                        ..default()
                    },
                    Pickable::default(),
                    ThemeBackgroundColor(tokens::PANE_BODY_BG),
                    LanguageChoice(language.clone()),
                ))
                .id();
            commands.entity(row).add_child(text);
            row
        })
        .collect::<Vec<_>>();
    let cancel = spawn_cancel_row(&mut commands);
    choices.push(cancel);

    let dialog = spawn_choice_overlay(&mut commands, "文本语言", &choices);
    commands
        .entity(dialog)
        .insert((LanguageDialog, ModalDialog))
        .observe(request_language)
        .observe(cancel_chooser);
}

/// 打开画质选择对话框。
pub(crate) fn request_quality_dialog(
    _: On<Activate>,
    settings: Res<EditorSettings>,
    blocking: Query<(), With<ModalDialog>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    if !blocking.is_empty() {
        return;
    }

    focus.clear();
    let mut choices = AtlasQuality::ALL
        .iter()
        .map(|quality| {
            let label = format!(
                "{}{}",
                quality.label(),
                if *quality == settings.atlas_quality {
                    "  ✓"
                } else {
                    ""
                }
            );
            let text = commands
                .spawn((
                    Text::new(label),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(14.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .id();
            let row = commands
                .spawn((
                    Node {
                        min_height: px(28),
                        display: Display::Flex,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(px(SPACE_SM)),
                        ..default()
                    },
                    Pickable::default(),
                    ThemeBackgroundColor(tokens::PANE_BODY_BG),
                    QualityChoice(*quality),
                ))
                .id();
            commands.entity(row).add_child(text);
            row
        })
        .collect::<Vec<_>>();
    let cancel = spawn_cancel_row(&mut commands);
    choices.push(cancel);

    let dialog = spawn_choice_overlay(&mut commands, "资源画质", &choices);
    commands
        .entity(dialog)
        .insert((QualityDialog, ModalDialog))
        .observe(request_quality)
        .observe(cancel_chooser);
}

/// 构建带标题与半透明背景的选择器。
fn spawn_choice_overlay(commands: &mut Commands, title: &str, choices: &[Entity]) -> Entity {
    let title = commands
        .spawn((
            Text::new(title),
            TextFont {
                font_size: bevy::text::FontSize::Px(16.0),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let list = commands
        .spawn(Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            width: percent(100),
            row_gap: px(SPACE_SM),
            ..default()
        })
        .id();
    commands.entity(list).add_children(choices);

    let panel = commands
        .spawn((
            Node {
                width: px(280),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                row_gap: px(SPACE_MD),
                padding: UiRect::all(px(SPACE_LG)),
                border: UiRect::all(px(BORDER_WIDTH)),
                border_radius: BorderRadius::all(px(BORDER_RADIUS)),
                ..default()
            },
            ThemeBackgroundColor(tokens::PANE_HEADER_BG),
            ThemeBorderColor(tokens::PANE_HEADER_BORDER),
        ))
        .id();
    commands.entity(panel).add_children(&[title, list]);

    let overlay = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                top: px(0),
                bottom: px(0),
                display: Display::Flex,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::default(),
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
        ))
        .id();
    commands.entity(overlay).add_child(panel);

    overlay
}

/// 请求切换语言。
pub(crate) fn request_language(
    click: On<PointerClick>,
    languages: Query<&LanguageChoice>,
    parents: Query<&ChildOf>,
    dialogs: Query<Entity, With<LanguageDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let mut current = click.original_event_target();
    let choice = loop {
        if let Ok(choice) = languages.get(current) {
            break choice;
        }
        let Ok(parent) = parents.get(current) else {
            return;
        };
        current = parent.parent();
    };

    requests.write(WorkspaceRequest::SetLanguage(choice.0.clone()));
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}

/// 语言菜单项。
#[derive(Component, Clone)]
pub(crate) struct LanguageChoice(pub(crate) String);

/// 选择器取消行。
#[derive(Component, Clone, Default)]
struct CancelChooser;

/// 构建选择器取消行。
fn spawn_cancel_row(commands: &mut Commands) -> Entity {
    let text = commands
        .spawn((
            Text::new("取消"),
            TextFont {
                font_size: bevy::text::FontSize::Px(14.0),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let row = commands
        .spawn((
            Node {
                min_height: px(28),
                display: Display::Flex,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(px(SPACE_SM)),
                ..default()
            },
            Pickable::default(),
            ThemeBackgroundColor(tokens::PANE_BODY_BG),
            CancelChooser,
        ))
        .id();
    commands.entity(row).add_child(text);
    row
}

/// 关闭语言/画质选择器。
fn cancel_chooser(
    click: On<PointerClick>,
    choices: Query<(), With<CancelChooser>>,
    parents: Query<&ChildOf>,
    language_dialogs: Query<Entity, With<LanguageDialog>>,
    quality_dialogs: Query<Entity, With<QualityDialog>>,
    mut commands: Commands,
) {
    let mut current = click.original_event_target();
    let mut found = false;
    loop {
        if choices.get(current).is_ok() {
            found = true;
            break;
        }
        let Ok(parent) = parents.get(current) else {
            break;
        };
        current = parent.parent();
    }
    if !found {
        return;
    }
    for dialog in language_dialogs.iter().chain(quality_dialogs.iter()) {
        commands.entity(dialog).try_despawn();
    }
}

/// 请求切换画质。
pub(crate) fn request_quality(
    click: On<PointerClick>,
    qualities: Query<&QualityChoice>,
    parents: Query<&ChildOf>,
    dialogs: Query<Entity, With<QualityDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let mut current = click.original_event_target();
    let choice = loop {
        if let Ok(choice) = qualities.get(current) {
            break choice;
        }
        let Ok(parent) = parents.get(current) else {
            return;
        };
        current = parent.parent();
    };

    requests.write(WorkspaceRequest::SetAtlasQuality(choice.0));
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}

/// 画质菜单项。
#[derive(Component, Clone, Copy)]
pub(crate) struct QualityChoice(pub(crate) AtlasQuality);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::catalog::StageEntry;

    /// 文本子控件聚焦时，撤销与翻页均留给输入框。
    #[test]
    fn focus_in_text_descendants_is_text_focus() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let root = world.spawn(EditableText::default()).id();
        let child = world.spawn(ChildOf(root)).id();
        let leaf = world.spawn(ChildOf(child)).id();
        let other = world.spawn_empty().id();
        let mut state =
            SystemState::<(Query<(), With<EditableText>>, Query<&ChildOf>)>::new(&mut world);
        let (inputs, parents) = state.get(&world).unwrap();
        for entity in [root, child, leaf] {
            assert!(text_focused(&InputFocus::from_entity(entity), &inputs, &parents));
        }
        assert!(!text_focused(&InputFocus::from_entity(other), &inputs, &parents));
    }

    /// 主修饰键、Shift 和 Windows 别名遵循平台约定。
    #[test]
    fn history_keys_respect_platform_and_text_focus() {
        let mut keys = ButtonInput::default();
        let primary = if cfg!(target_os = "macos") {
            KeyCode::SuperRight
        } else {
            KeyCode::ControlRight
        };
        keys.press(KeyCode::KeyZ);
        assert_eq!(history_shortcut(&keys, false), None);
        keys.press(primary);
        assert_eq!(history_shortcut(&keys, false), Some(HistoryCommand::Undo));
        assert_eq!(history_shortcut(&keys, true), None);
        keys.press(KeyCode::ShiftLeft);
        assert_eq!(history_shortcut(&keys, false), Some(HistoryCommand::Redo));
        assert_eq!(history_shortcut(&keys, true), None);
        keys.press(KeyCode::AltRight);
        assert_eq!(history_shortcut(&keys, false), None);
        let mut keys = ButtonInput::default();
        keys.press(primary);
        keys.press(KeyCode::KeyY);
        assert_eq!(
            history_shortcut(&keys, false),
            cfg!(target_os = "windows").then_some(HistoryCommand::Redo)
        );
        assert_eq!(history_shortcut(&keys, true), None);
        keys.press(KeyCode::ShiftLeft);
        assert_eq!(history_shortcut(&keys, false), None);
    }

    /// 加载时遮住旧文档，失败后仍能回到尚未替换的文档。
    #[test]
    fn welcome_preserves_the_previous_document_on_stage_failure() {
        use StagePhase as S;
        use WorkspacePhase as W;
        assert_eq!(WelcomeView::resolve(W::Empty, S::None, false), WelcomeView::Empty);
        assert_eq!(WelcomeView::resolve(W::Preparing, S::Ready, true), WelcomeView::Scanning);
        assert_eq!(WelcomeView::resolve(W::Failed, S::None, false), WelcomeView::WorkspaceFailed);
        assert_eq!(WelcomeView::resolve(W::Ready, S::None, false), WelcomeView::ChooseStage);
        assert_eq!(WelcomeView::resolve(W::Ready, S::Preparing, true), WelcomeView::Loading);
        assert_eq!(WelcomeView::resolve(W::Ready, S::Failed, false), WelcomeView::StageFailed);
        assert_eq!(WelcomeView::resolve(W::Ready, S::Failed, true), WelcomeView::Desk);
        assert_eq!(WelcomeView::resolve(W::Ready, S::Ready, true), WelcomeView::Desk);
    }

    /// 目录搜索覆盖旧上限以外的条目，并校正搜索结果的末页。
    #[test]
    fn stage_catalog_paginates_and_searches_beyond_the_old_limit() {
        let stages: Vec<_> = (0..2_021)
            .map(|index| StageEntry {
                path: RelPath::parse(&format!("stage/征服/Été{index}.btl")).unwrap(),
                name: format!("Été{index}"),
                category: "征服".to_owned(),
                size: 0,
                header: None,
                supported: index % 2 == 1,
            })
            .collect();
        let (rows, total, page, pages) = stage_page(&stages, "  征服 ", false, usize::MAX);
        assert_eq!((rows.len(), total, page, pages), (1, 2_021, 101, 102));
        assert_eq!(rows[0].name, "Été2020");
        let (rows, total, page, pages) = stage_page(&stages, "STAGE\\征服\\ÉTÉ2019", true, 0);
        assert_eq!((rows.len(), total, page, pages), (1, 1, 0, 1));
        assert_eq!(rows[0].name, "Été2019");
        for (list, filter) in [(&stages[..], "ÉTÉ2020"), (&stages[..0], "")] {
            let (rows, total, page, pages) = stage_page(list, filter, true, usize::MAX);
            assert_eq!((rows.len(), total, page, pages), (0, 0, 0, 1));
        }
    }
}
