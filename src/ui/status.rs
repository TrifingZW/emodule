//! 状态栏场景与状态显示。

use bevy::{
    feathers::{
        containers::flex_spacer,
        display::{label_dim, label_small},
        theme::{ThemeBackgroundColor, ThemeBorderColor},
        tokens,
    },
    prelude::*,
};

use crate::{
    state::{EditorState, StatusText},
    wc4::StageDocument,
    workspace::{Workspace, WorkspaceReport},
};

use super::{BORDER_WIDTH, SPACE_LG, STATUS_BAR_HEIGHT};

/// 构建底部状态栏。
pub(super) fn status_bar() -> impl Scene {
    bsn! {
        Node {
            height: px(STATUS_BAR_HEIGHT),
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Start,
            column_gap: px(SPACE_LG),
            padding: UiRect::horizontal(px(SPACE_LG)),
            border: UiRect::top(px(BORDER_WIDTH)),
        }
        ThemeBackgroundColor(tokens::PANE_HEADER_BG)
        ThemeBorderColor(tokens::PANE_HEADER_BORDER)
        Children [
            @label_dim("Ready") StatusText
            --
            @flex_spacer()
            --
            @label_small("bevy_ui + feathers")
        ]
    }
}

/// 当编辑器状态、Workspace 或场景变化时刷新状态文本。
pub(crate) fn update_status(
    state: Res<EditorState>,
    workspace: Option<Res<Workspace>>,
    document: Option<Res<StageDocument>>,
    report: Res<WorkspaceReport>,
    mut status: Single<&mut Text, With<StatusText>>,
) {
    let mut parts = vec![state.status_line()];

    if let Some(workspace) = workspace.as_deref() {
        parts.push(format!("Workspace: {}", workspace.name));
    }
    if let Some(document) = document.as_deref() {
        parts.push(format!("Stage: {}", document.label()));
        parts.push(format!(
            "Map: {}×{}",
            document.btl.master.map_width, document.btl.master.map_height
        ));
        if document.bin_dirty {
            parts.push("地形*".to_owned());
        }
        if document.btl_dirty {
            parts.push("场景*".to_owned());
        }
    }

    let warnings = report.warnings.len();
    if !report.errors.is_empty() {
        parts.push(format!("错误 {}", report.errors.len()));
    }
    if warnings > 0 {
        parts.push(format!("警告 {warnings}"));
    }
    if report.errors.is_empty() && warnings == 0 && workspace.is_some() {
        parts.push("资源正常".to_owned());
    }

    let line = parts.join(" | ");
    if status.0 != line {
        status.0 = line;
    }
}
