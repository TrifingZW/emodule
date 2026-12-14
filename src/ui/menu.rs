//! 菜单栏场景与菜单动作。

use bevy::{
    ecs::system::SystemParam,
    feathers::{
        containers::flex_spacer,
        controls::{
            FeathersMenu, FeathersMenuButton, FeathersMenuDivider, FeathersMenuItem,
            FeathersMenuPopup,
        },
        display::caption,
        theme::{ThemeBackgroundColor, ThemeBorderColor},
        tokens,
    },
    prelude::*,
    ui::InteractionDisabled,
    ui_widgets::Activate,
};

use crate::{
    camera::reset_camera,
    ui::{
        BORDER_WIDTH, CONTROL_GAP, SPACE_MD,
        dialogs::{AboutDialog, show_about},
        inspector::EditSession,
        workspace::{
            ModalDialog, request_close_workspace, request_language_dialog, request_open_recent,
            request_open_stage_browser, request_open_workspace, request_quality_dialog,
            request_quit, request_reload_stage, request_reload_workspace, request_report,
            request_save,
        },
    },
    wc4::StageDocument,
    workspace::{PendingActionSlot, StagePhase, WorkspaceNotice, WorkspacePhase},
};

/// 统一拦截准备期、待确认及弹窗中的文档输入。
#[derive(SystemParam)]
pub(crate) struct EditGate<'w, 's> {
    workspace: Res<'w, WorkspacePhase>,
    stage: Res<'w, StagePhase>,
    pending: Res<'w, PendingActionSlot>,
    notice: Res<'w, WorkspaceNotice>,
    dialogs: Query<'w, 's, (), DialogFilter>,
}

/// 会阻止文档输入的两类窗口。
type DialogFilter = Or<(With<ModalDialog>, With<AboutDialog>)>;

impl EditGate<'_, '_> {
    /// 提示排队到弹窗生成之间也不能执行快捷键。
    pub(super) fn modal(&self) -> bool {
        self.pending.prompt().is_some() || self.notice.0.is_some() || !self.dialogs.is_empty()
    }

    /// 文档是否可接收输入；调用方另行检查文档及其代次。
    pub(super) fn ready(&self) -> bool {
        *self.workspace == WorkspacePhase::Ready
            && *self.stage == StagePhase::Ready
            && !self.modal()
    }
}

/// 菜单与键盘共用的文档历史命令。
#[derive(Component, Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum HistoryCommand {
    /// 撤销最近一步。
    #[default]
    Undo,
    /// 重做最近撤销的一步。
    Redo,
}

impl HistoryCommand {
    /// 可用性按当前手势提交后的历史判断。
    pub(super) fn available(
        self,
        gate: &EditGate,
        session: &EditSession,
        doc: &StageDocument,
    ) -> bool {
        if !gate.ready() || session.blocked() {
            return false;
        }
        match self {
            Self::Undo => doc.history.can_undo(),
            Self::Redo => doc.history.can_redo(),
        }
    }

    /// 请求绑定发出时的文档，收齐输入后再次检查。
    pub(super) fn request(
        self,
        gate: &EditGate,
        session: &mut EditSession,
        document: Option<&StageDocument>,
    ) {
        if let Some(doc) = document
            && self.available(gate, session, doc)
        {
            session.request_history(doc.epoch, self);
        }
    }
}

/// 禁用项即使收到迟到的激活事件也不执行。
fn request_history(
    activate: On<Activate>,
    items: Query<&HistoryCommand, Without<InteractionDisabled>>,
    gate: EditGate,
    document: Option<Res<StageDocument>>,
    mut session: ResMut<EditSession>,
) {
    if let Ok(command) = items.get(activate.event_target()) {
        command.request(&gate, &mut session, document.as_deref());
    }
}

/// 只在可用性变化时更新 Feathers 禁用状态。
pub(crate) fn sync_history_menu(
    gate: EditGate,
    document: Option<Res<StageDocument>>,
    session: Res<EditSession>,
    items: Query<(Entity, &HistoryCommand, Has<InteractionDisabled>)>,
    mut commands: Commands,
) {
    for (entity, command, disabled) in &items {
        let enabled =
            document.as_deref().is_some_and(|doc| command.available(&gate, &session, doc));
        // enabled 表示期望可交互，disabled 表示当前带有禁用件；同真同假即需要切换。
        if enabled == disabled {
            if enabled {
                commands.entity(entity).try_remove::<InteractionDisabled>();
            } else {
                commands.entity(entity).try_insert(InteractionDisabled);
            }
        }
    }
}

/// 构建应用菜单栏。
pub(super) fn menu_bar() -> impl Scene {
    bsn! {
        Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            padding: UiRect::axes(px(SPACE_MD), px(SPACE_MD)),
            column_gap: px(CONTROL_GAP),
            border: UiRect::bottom(px(BORDER_WIDTH)),
        }
        ThemeBackgroundColor(tokens::PANE_HEADER_BG)
        ThemeBorderColor(tokens::PANE_HEADER_BORDER)
        Children [
            @FeathersMenu
            Children [
                @FeathersMenuButton {
                    @caption: bsn! { @caption("文件") }
                }
                --
                @FeathersMenuPopup
                Children [
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("打开 MOD 工作区…") }
                    }
                    on(request_open_workspace)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("打开场景…") }
                    }
                    on(request_open_stage_browser)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("最近工作区…") }
                    }
                    on(request_open_recent)
                    --
                    @FeathersMenuDivider
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("保存") }
                    }
                    on(request_save)
                    --
                    @FeathersMenuDivider
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("关闭工作区") }
                    }
                    on(request_close_workspace)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("退出") }
                    }
                    on(request_quit)
                ]
            ]
            --
            @FeathersMenu
            Children [
                @FeathersMenuButton {
                    @caption: bsn! { @caption("编辑") }
                }
                --
                @FeathersMenuPopup
                Children [
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("撤销") }
                    }
                    HistoryCommand::Undo
                    InteractionDisabled
                    on(request_history)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("重做") }
                    }
                    HistoryCommand::Redo
                    InteractionDisabled
                    on(request_history)
                ]
            ]
            --
            @FeathersMenu
            Children [
                @FeathersMenuButton {
                    @caption: bsn! { @caption("工作区") }
                }
                --
                @FeathersMenuPopup
                Children [
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("重新加载场景") }
                    }
                    on(request_reload_stage)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("重新加载工作区") }
                    }
                    on(request_reload_workspace)
                    --
                    @FeathersMenuDivider
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("文本语言…") }
                    }
                    on(request_language_dialog)
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("资源画质…") }
                    }
                    on(request_quality_dialog)
                    --
                    @FeathersMenuDivider
                    --
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("资源报告") }
                    }
                    on(request_report)
                ]
            ]
            --
            @FeathersMenu
            Children [
                @FeathersMenuButton {
                    @caption: bsn! { @caption("视图") }
                }
                --
                @FeathersMenuPopup
                Children [
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("取景到当前地图") }
                    }
                    on(reset_camera)
                ]
            ]
            --
            @FeathersMenu
            Children [
                @FeathersMenuButton {
                    @caption: bsn! { @caption("帮助") }
                }
                --
                @FeathersMenuPopup
                Children [
                    @FeathersMenuItem {
                        @caption: bsn! { @caption("关于") }
                    }
                    on(show_about)
                ]
            ]
            --
            @flex_spacer()
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// “关于”不带工作区弹窗标记，也必须拦截文档命令。
    #[test]
    fn gate_covers_about_and_pending_notices() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        world.insert_resource(WorkspacePhase::Ready);
        world.insert_resource(StagePhase::Ready);
        world.init_resource::<PendingActionSlot>();
        world.init_resource::<WorkspaceNotice>();
        let mut state = SystemState::<EditGate>::new(&mut world);
        assert!(state.get(&world).unwrap().ready());
        let about = world.spawn(AboutDialog).id();
        assert!(!state.get(&world).unwrap().ready());
        world.despawn(about);
        let modal = world.spawn(ModalDialog).id();
        assert!(!state.get(&world).unwrap().ready());
        world.despawn(modal);
        world.insert_resource(StagePhase::Preparing);
        assert!(!state.get(&world).unwrap().ready());
        world.insert_resource(StagePhase::Ready);
        world.resource_mut::<WorkspaceNotice>().set("提示", "保存失败");
        assert!(!state.get(&world).unwrap().ready());
    }
}
