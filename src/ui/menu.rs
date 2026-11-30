//! 菜单栏场景与菜单动作。

use bevy::{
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
};

use crate::{
    camera::reset_camera,
    ui::{
        BORDER_WIDTH, CONTROL_GAP, SPACE_MD,
        dialogs::show_about,
        workspace::{
            request_close_workspace, request_language_dialog, request_open_recent,
            request_open_stage_browser, request_open_workspace, request_quality_dialog,
            request_quit, request_reload_stage, request_reload_workspace, request_report,
            request_save,
        },
    },
};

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
