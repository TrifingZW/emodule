//! 编辑器对话框与对话框动作。

use bevy::{
    feathers::{
        controls::{ButtonVariant, FeathersButton, FeathersDialogFooter, FeathersFloatingDialog},
        display::{caption, label_dim},
    },
    prelude::*,
    ui_widgets::{Activate, RequestClose},
};

/// 标记 About 对话框。
#[derive(Component, Clone, Default)]
pub(crate) struct AboutDialog;

/// 打开 About 对话框。
pub(crate) fn show_about(
    _: On<Activate>,
    dialogs: Query<(), With<AboutDialog>>,
    mut commands: Commands,
) {
    if !dialogs.is_empty() {
        return;
    }

    commands.spawn_scene(bsn! {
        @FeathersFloatingDialog {
            @title: {"About".to_owned()},
            @width: px(380),
            @contents: bsn_list! {
                @caption("EModule: WC4 MOD map editor.")
                --
                @label_dim("Workspace 模式：游戏资源完全来自所选 MOD。")
                --
                @label_dim("Ctrl+O 打开工作区，Ctrl+Shift+O 打开场景，Ctrl+S 保存。")
                --
                @label_dim("Ctrl+W 关闭工作区，F5 重载场景，PageUp/PageDown 切换场景。")
                --
                @FeathersDialogFooter
                Children [
                    @FeathersButton {
                        @variant: ButtonVariant::Primary,
                        @caption: bsn! { @caption("关闭") },
                    }
                    on(close_about)
                ]
            }
        }
        on(close_about_request)
        AboutDialog
    });
}

/// 关闭 About 对话框。
fn close_about(_: On<Activate>, dialogs: Query<Entity, With<AboutDialog>>, mut commands: Commands) {
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}

/// 处理 About 对话框的关闭请求。
fn close_about_request(
    _: On<RequestClose>,
    dialogs: Query<Entity, With<AboutDialog>>,
    mut commands: Commands,
) {
    for dialog in &dialogs {
        commands.entity(dialog).try_despawn();
    }
}
