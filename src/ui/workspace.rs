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
    ui::{Overflow, OverflowAxis},
    ui_widgets::{Activate, RequestClose, ScrollArea},
    window::{FileDragAndDrop, WindowCloseRequested},
};

use crate::{
    wc4::StageDocument,
    workspace::{
        AtlasQuality, DirtyPromptRequested, EditorSettings, PendingActionSlot, RelPath, StagePhase,
        Workspace, WorkspaceCatalog, WorkspaceEpoch, WorkspaceNotice, WorkspacePhase,
        WorkspaceRequest,
    },
};

use super::{BORDER_RADIUS, BORDER_WIDTH, CONTROL_GAP, SPACE_LG, SPACE_MD, SPACE_SM};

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
pub(crate) struct StageBrowser;

/// 场景浏览器搜索框。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserSearch;

/// 场景浏览器列表容器。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserList;

/// 场景浏览器计数文本。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserCount;

/// 场景浏览器已填充标记。
#[derive(Component, Clone, Default)]
pub(crate) struct StageBrowserFilled;

/// 最近工作区列表已填充标记。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentFilled;

/// 场景浏览器的场景选择行。
#[derive(Component, Clone)]
struct StageChoice {
    path: RelPath,
    supported: bool,
}

/// 最近工作区对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentWorkspaceDialog;

/// 最近工作区选择行。
#[derive(Component, Clone)]
struct RecentChoice(std::path::PathBuf);

/// 脏数据确认对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct DirtyDialog;

/// 提示对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct NoticeDialog;

/// 标记会阻塞其它模态界面的对话框。
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct ModalDialog;

/// 构建视口内的 Workspace 欢迎/加载遮罩。
pub(super) fn welcome_overlay() -> impl Scene {
    bsn! {
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            top: px(0),
            bottom: px(0),
            display: Display::Flex,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            padding: px(SPACE_LG),
        }
        WelcomeOverlay
        Visibility::Hidden
        Children [
            Node {
                width: px(480),
                max_width: percent(100),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: px(SPACE_MD),
                padding: UiRect::all(px(SPACE_LG)),
                border: UiRect::all(px(BORDER_WIDTH)),
                border_radius: BorderRadius::all(px(BORDER_RADIUS)),
            }
            ThemeBackgroundColor(tokens::PANE_HEADER_BG)
            ThemeBorderColor(tokens::PANE_HEADER_BORDER)
            Children [
                @caption("EModule Workspace")
                WelcomeTitle
                --
                @label_dim("")
                WelcomeHint
                --
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    column_gap: px(CONTROL_GAP),
                    flex_wrap: FlexWrap::Wrap,
                }
                WelcomeActions
                Children [
                    @FeathersButton {
                        @variant: ButtonVariant::Primary,
                        @caption: bsn! { @caption("打开 MOD 工作区…") },
                    }
                    on(request_open_workspace)
                    --
                    @FeathersButton {
                        @variant: ButtonVariant::Normal,
                        @caption: bsn! { @caption("打开场景…") },
                    }
                    on(request_open_stage_browser)
                    --
                    @FeathersButton {
                        @variant: ButtonVariant::Normal,
                        @caption: bsn! { @caption("最近工作区…") },
                    }
                    on(request_open_recent)
                ]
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
    if pending.0.is_some() || !blocking.is_empty() {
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

/// 同步欢迎遮罩显示内容。
pub(crate) fn sync_welcome_overlay(
    phase: Res<WorkspacePhase>,
    stage_phase: Res<StagePhase>,
    document: Option<Res<StageDocument>>,
    mut overlay: Query<&mut Visibility, With<WelcomeOverlay>>,
    mut title: Query<&mut Text, (With<WelcomeTitle>, Without<WelcomeOverlay>)>,
    mut hint: Query<&mut Text, (With<WelcomeHint>, Without<WelcomeTitle>)>,
) {
    let (show, title_text, hint_text) = match (*phase, *stage_phase, document.is_some()) {
        (WorkspacePhase::Preparing, _, _) => (true, "正在打开工作区…", "正在扫描 MOD 资源"),
        (WorkspacePhase::Empty, _, _) => {
            (true, "打开 MOD 工作区", "选择解包 APK 根目录或 assets 目录；游戏资源将完全来自 MOD。")
        }
        (WorkspacePhase::Failed, _, _) => {
            (true, "工作区不可用", "请查看提示对话框，或选择其他工作区。")
        }
        (_, StagePhase::Preparing, _) => (true, "正在加载场景…", "正在解析场景与地形数据"),
        (_, StagePhase::Failed, true) => (false, "", ""),
        (_, StagePhase::Failed, false) => (true, "场景加载失败", "请选择其他场景或重新加载工作区"),
        (_, _, true) => (false, "", ""),
        (_, _, false) => (true, "选择场景", "打开场景浏览器以选择要编辑的 .btl 场景。"),
    };

    if let Ok(mut visibility) = overlay.single_mut() {
        *visibility = if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if let Ok(mut text) = title.single_mut() {
        text.0 = title_text.to_owned();
    }
    if let Ok(mut text) = hint.single_mut() {
        text.0 = hint_text.to_owned();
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
                    @caption("打开场景")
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
                        height: px(420),
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow {
                            x: OverflowAxis::Clip,
                            y: OverflowAxis::Scroll,
                        },
                    }
                    ScrollArea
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
                Children [
                    @caption("点击场景以加载")
                    --
                    @FeathersButton {
                        @caption: bsn! { @caption("关闭") },
                    }
                    on(close_stage_browser)
                ]
            }
        }
        on(close_dialog)
        on(choose_stage)
        StageBrowser
        ModalDialog
    });
}

/// 场景场景浏览器出现后填充初始列表。
pub(crate) fn populate_stage_browser(
    browsers: Query<Entity, (With<StageBrowser>, Without<StageBrowserFilled>)>,
    lists: Query<Entity, With<StageBrowserList>>,
    mut counts: Query<&mut Text, With<StageBrowserCount>>,
    catalog: Option<Res<WorkspaceCatalog>>,
    mut commands: Commands,
) {
    let (Ok(browser), Ok(list), Some(catalog)) = (browsers.single(), lists.single(), catalog)
    else {
        return;
    };

    rebuild_stage_list(&mut commands, list, &catalog, "");
    if let Ok(mut text) = counts.single_mut() {
        let unsupported = catalog.stages.iter().filter(|entry| !entry.supported).count();
        text.0 = format!("共 {} 个场景，{} 个旧格式暂不支持", catalog.stages.len(), unsupported);
    }
    commands.entity(browser).insert(StageBrowserFilled);
}

/// 重建场景列表。
fn rebuild_stage_list(
    commands: &mut Commands,
    list: Entity,
    catalog: &WorkspaceCatalog,
    filter: &str,
) -> usize {
    commands.entity(list).despawn_related::<Children>();
    let filter = filter.trim().to_ascii_lowercase();
    let matches = catalog
        .stages
        .iter()
        .filter(|entry| {
            filter.is_empty()
                || entry.path.display().to_ascii_lowercase().contains(&filter)
                || entry.name.to_ascii_lowercase().contains(&filter)
                || entry.category.to_ascii_lowercase().contains(&filter)
        })
        .take(2000)
        .cloned()
        .collect::<Vec<_>>();

    let rows = matches
        .into_iter()
        .map(|entry| {
            let mut label = entry.path.display();
            if let Some(header) = entry.header {
                label.push_str(&format!(
                    "  [v{} map {} {}×{}]",
                    header.version, header.map_index, header.width, header.height
                ));
            }
            label.push_str(&format!("  {}", format_size(entry.size)));
            if !entry.supported {
                label.push_str("  [旧格式暂不支持]");
            }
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
                    StageChoice {
                        path: entry.path,
                        supported: entry.supported,
                    },
                ))
                .id();
            commands.entity(row).add_child(text);
            row
        })
        .collect::<Vec<_>>();

    commands.entity(list).add_children(&rows);
    rows.len()
}

/// 将字节数格式化为可读大小。
fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// 搜索框变化时筛选场景。
pub(crate) fn filter_stage_browser(
    search: Query<&EditableText, (With<StageBrowserSearch>, Changed<EditableText>)>,
    catalog: Option<Res<WorkspaceCatalog>>,
    lists: Query<Entity, With<StageBrowserList>>,
    browsers: Query<Entity, With<StageBrowser>>,
    mut counts: Query<&mut Text, With<StageBrowserCount>>,
    mut commands: Commands,
) {
    let (Ok(text), Some(catalog)) = (search.single(), catalog) else {
        return;
    };
    let Ok(list) = lists.single() else {
        return;
    };

    let filter = text.value().to_string();
    let count = rebuild_stage_list(&mut commands, list, &catalog, &filter);
    if let Ok(mut text) = counts.single_mut() {
        if filter.trim().is_empty() {
            let unsupported = catalog.stages.iter().filter(|entry| !entry.supported).count();
            text.0 =
                format!("共 {} 个场景，{} 个旧格式暂不支持", catalog.stages.len(), unsupported);
        } else {
            text.0 = format!("匹配 {count} 个场景");
        }
    }
    if let Ok(browser) = browsers.single() {
        commands.entity(browser).insert(StageBrowserFilled);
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
    click: On<PointerClick>,
    choices: Query<&StageChoice>,
    parents: Query<&ChildOf>,
    browsers: Query<Entity, With<StageBrowser>>,
    mut notice: ResMut<WorkspaceNotice>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let mut current = click.original_event_target();
    let choice = loop {
        if let Ok(choice) = choices.get(current) {
            break choice;
        }
        let Ok(parent) = parents.get(current) else {
            return;
        };
        current = parent.parent();
    };

    if !choice.supported {
        notice
            .set("暂不支持该场景格式", "该 .btl 使用编辑器尚未识别的旧版布局，当前场景保持不变。");
        return;
    }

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
                }
                Children [
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        width: percent(100),
                    }
                    RecentListMarker
                ]
            }
        }
        on(close_dialog)
        on(choose_recent)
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

    let rows = settings
        .workspaces
        .iter()
        .cloned()
        .map(|record| {
            let missing = !record.path.is_dir();
            let label = if missing {
                format!("{}  [缺失]  {}", record.name, record.path.display())
            } else {
                format!("{}  {}", record.name, record.path.display())
            };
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
                        min_height: px(30),
                        display: Display::Flex,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(px(SPACE_SM)),
                        ..default()
                    },
                    Pickable::default(),
                    ThemeBackgroundColor(tokens::PANE_BODY_BG),
                    RecentChoice(record.path),
                ))
                .id();
            commands.entity(row).add_child(text);
            row
        })
        .collect::<Vec<_>>();

    commands.entity(list).add_children(&rows);
    commands.entity(dialog).insert(RecentFilled);
}

/// 最近工作区列表容器标记。
#[derive(Component, Clone, Default)]
pub(crate) struct RecentListMarker;

/// 选择最近工作区。
fn choose_recent(
    click: On<PointerClick>,
    choices: Query<&RecentChoice>,
    parents: Query<&ChildOf>,
    dialogs: Query<Entity, With<RecentWorkspaceDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    let mut current = click.original_event_target();
    let choice = loop {
        if let Ok(choice) = choices.get(current) {
            break choice;
        }
        let Ok(parent) = parents.get(current) else {
            return;
        };
        current = parent.parent();
    };

    requests.write(WorkspaceRequest::Open(choice.0.clone()));
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}

/// 同步脏数据确认对话框。
pub(crate) fn sync_dirty_dialog(
    requested: Option<Res<DirtyPromptRequested>>,
    pending: Res<PendingActionSlot>,
    dialogs: Query<(), With<DirtyDialog>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    if requested.is_none() || pending.0.is_none() || !dialogs.is_empty() {
        return;
    }

    focus.clear();
    commands.spawn_scene(bsn! {
        @FeathersDialog {
            @width: px(440),
            @contents: bsn_list! {
                @FeathersDialogHeader
                Children [
                    @caption("未保存的修改")
                    --
                    @FeathersDialogClose
                ]
                --
                @FeathersDialogBody
                Children [
                    @caption("当前场景有未保存的修改。")
                    --
                    @label_dim("保存后继续、放弃修改，或取消当前操作。")
                ]
                --
                @FeathersDialogFooter
                Children [
                    @FeathersButton {
                        @caption: bsn! { @caption("取消") },
                    }
                    on(cancel_pending_button)
                    --
                    @FeathersButton {
                        @variant: ButtonVariant::Normal,
                        @caption: bsn! { @caption("放弃修改") },
                    }
                    on(confirm_discard)
                    --
                    @FeathersButton {
                        @variant: ButtonVariant::Primary,
                        @caption: bsn! { @caption("保存并继续") },
                    }
                    on(confirm_save)
                ]
            }
        }
        DirtyDialog
        ModalDialog
        on(cancel_pending)
    });
}

/// 保存并继续。
fn confirm_save(
    _: On<Activate>,
    dialogs: Query<Entity, With<DirtyDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    requests.write(WorkspaceRequest::ConfirmSave);
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
    commands.remove_resource::<DirtyPromptRequested>();
}

/// 放弃修改并继续。
fn confirm_discard(
    _: On<Activate>,
    dialogs: Query<Entity, With<DirtyDialog>>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    requests.write(WorkspaceRequest::ConfirmDiscard);
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
    commands.remove_resource::<DirtyPromptRequested>();
}

/// 取消挂起操作。
fn cancel_pending(
    _: On<RequestClose>,
    dialogs: Query<Entity, With<DirtyDialog>>,
    mut pending: ResMut<PendingActionSlot>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    pending.0 = None;
    requests.write(WorkspaceRequest::CancelPending);
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
    commands.remove_resource::<DirtyPromptRequested>();
}

/// 取消按钮动作。
fn cancel_pending_button(
    _: On<Activate>,
    dialogs: Query<Entity, With<DirtyDialog>>,
    mut pending: ResMut<PendingActionSlot>,
    mut requests: MessageWriter<WorkspaceRequest>,
    mut commands: Commands,
) {
    pending.0 = None;
    requests.write(WorkspaceRequest::CancelPending);
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
    commands.remove_resource::<DirtyPromptRequested>();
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

/// 处理 Workspace 快捷键。
#[allow(clippy::too_many_arguments)]
pub(crate) fn workspace_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    text_inputs: Query<(), With<EditableText>>,
    phase: Res<WorkspacePhase>,
    catalog: Option<Res<WorkspaceCatalog>>,
    document: Option<Res<StageDocument>>,
    pending: Res<PendingActionSlot>,
    modals: Query<(), With<ModalDialog>>,
    mut commands: Commands,
    mut requests: MessageWriter<WorkspaceRequest>,
) {
    if pending.0.is_some() || !modals.is_empty() {
        return;
    }

    let control = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let text_focused = focus.get().is_some_and(|entity| text_inputs.contains(entity));

    if control && keys.just_pressed(KeyCode::KeyO) {
        if shift {
            if *phase == WorkspacePhase::Ready && catalog.is_some() {
                spawn_stage_browser(&mut commands);
            }
        } else {
            requests.write(WorkspaceRequest::PickFolder);
        }
    }
    if control && keys.just_pressed(KeyCode::KeyS) {
        requests.write(WorkspaceRequest::Save);
    }
    if control && keys.just_pressed(KeyCode::KeyW) {
        requests.write(WorkspaceRequest::Close);
    }
    if keys.just_pressed(KeyCode::F5) {
        requests.write(WorkspaceRequest::ReloadStage);
    }

    // 文本编辑时方向键由输入框处理，不切换场景。
    if !text_focused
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
