//! 编辑器外壳场景与共享布局常量。

mod dialogs;
mod inspector;
mod menu;
mod status;
mod viewport;
pub(crate) mod workspace;

use bevy::{input_focus::tab_navigation::TabGroup, prelude::*};

use crate::camera::MapCamera;

pub(crate) use inspector::{EditSession, collect_edits, pointer_released, update_tile_details};
pub(crate) use menu::sync_history_menu;
pub(crate) use status::update_status;
pub(crate) use viewport::sync_hide_city_names_toggle;
pub(crate) use workspace::{
    close_dialogs_on_workspace_change, handle_file_drop, handle_window_close,
    populate_recent_dialog, sync_dirty_dialog, sync_notice_dialog, sync_stage_browser,
    sync_welcome_overlay, update_window_title, workspace_shortcuts,
};

/// 检查器面板宽度（逻辑像素）。
pub(crate) const INSPECTOR_WIDTH: f32 = 350.0;

/// 视口清屏颜色。
pub(crate) const VIEWPORT_CLEAR_COLOR: Color = Color::srgb(0.035, 0.067, 0.079);

/// 深色工作台表面、分隔线与强调色。
const SURFACE: Color = Color::srgb(0.071, 0.102, 0.114);
const LINE: Color = Color::srgb(0.187, 0.263, 0.271);
const INK: Color = Color::srgb(0.929, 0.957, 0.945);
const MUTED: Color = Color::srgb(0.660, 0.763, 0.756);
const ACCENT: Color = Color::srgb(0.412, 0.869, 0.735);

/// 构建使用编辑器字体的文本；控件文字仍使用 Feathers 的交互主题。
fn ui_text(value: impl Into<String>, size: f32, color: Color) -> impl Scene {
    bsn! {
        Text({value.into()})
        TextFont { font_size: bevy::text::FontSize::Px(size) }
        TextColor(color)
        bevy::picking::Pickable::IGNORE
    }
}

/// 状态栏高度（逻辑像素）。
pub(crate) const STATUS_BAR_HEIGHT: f32 = 24.0;

/// 视口内浮动覆盖层的内边距。
pub(crate) const VIEWPORT_INSET: f32 = 8.0;

/// 统一的边框宽度（逻辑像素）。
pub(crate) const BORDER_WIDTH: f32 = 2.0;

pub(crate) const BORDER_RADIUS: f32 = 6.0;

/// 相关控件之间的小间距。
pub(crate) const SPACE_SM: f32 = 4.0;

/// 同一行控件之间的间距。
pub(crate) const CONTROL_GAP: f32 = 6.0;

/// 紧凑表面的中等间距。
pub(crate) const SPACE_MD: f32 = 6.0;

/// 面板主体的较大间距。
pub(crate) const SPACE_LG: f32 = 8.0;

/// 包含地图相机与编辑器 UI 的场景列表。
pub(crate) fn root_scene() -> impl SceneList {
    bsn_list! {
        Camera2d
        MapCamera
        --
        @editor_root()
    }
}

/// 地图编辑台；隐藏时保留视口几何，以供场景载入时计算取景。
#[derive(Component, Clone, Default)]
pub(crate) struct WelcomeViewportDesk;

/// 构建编辑器布局：菜单栏、工作区首页、地图编辑台和状态栏。
fn editor_root() -> impl Scene {
    bsn! {
        Node {
            width: percent(100),
            height: percent(100),
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Stretch,
            justify_content: JustifyContent::Start,
        }
        TabGroup
        Children [
            @menu::menu_bar()
            --
            Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                min_height: px(0),
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
            }
            Children [
                Node {
                    width: percent(100),
                    min_width: px(0),
                    min_height: px(0),
                }
                Visibility::Hidden
                WelcomeViewportDesk
                Children [
                    @viewport::viewport()
                    --
                    @inspector::inspector()
                ]
                --
                @workspace::welcome_overlay()
            ]
            --
            @status::status_bar()
        ]
    }
}
