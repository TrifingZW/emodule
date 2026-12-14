//! 底栏中的文档状态与资源报告入口。

use bevy::{
    feathers::{controls::FeathersToolButton, display::caption},
    prelude::*,
};

use crate::{
    wc4::StageDocument,
    workspace::{StagePhase, Workspace, WorkspacePhase, WorkspaceReport},
};

use super::{
    INK, LINE, SPACE_LG, STATUS_BAR_HEIGHT, SURFACE, inspector::EditSession, ui_text,
    workspace::request_report,
};

/// 标记底栏中的文档状态文本。
#[derive(Component, Clone, Default)]
pub(crate) struct DocumentStatus;

/// 标记资源报告入口的文本。
#[derive(Component, Clone, Default)]
pub(crate) struct ReportStatus;

/// 构建固定高度的文档状态栏和资源报告入口。
pub(super) fn status_bar() -> impl Scene {
    bsn! {
        Node {
            height: px(STATUS_BAR_HEIGHT),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            column_gap: px(SPACE_LG),
            padding: UiRect::horizontal(px(SPACE_LG)),
            border: UiRect::top(px(1)),
        }
        BackgroundColor(SURFACE)
        BorderColor::all(LINE)
        Children [
            Node {
                flex_grow: 1.0,
                min_width: px(0),
                height: percent(100),
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
            }
            Children [
                @ui_text("未打开工作区", 14.0, INK)
                TextLayout::no_wrap()
                DocumentStatus
            ]
            --
            @FeathersToolButton {
                @caption: bsn! { @caption("资源报告") ReportStatus },
            }
            on(request_report)
        ]
    }
}

/// 生成文档状态；脏标记优先于由格式决定的只读状态。
fn document_state(dirty: bool, scene_writable: bool, terrain_writable: bool) -> &'static str {
    match (dirty, scene_writable, terrain_writable) {
        (true, _, _) => "有未保存修改",
        (false, true, true) => "无未保存修改",
        (false, false, false) => "只读",
        _ => "部分只读",
    }
}

/// 只列出尚未确认保存的物理文件。
fn pending_files(btl: bool, bin: bool) -> &'static str {
    match (btl, bin) {
        (true, true) => " · BTL、BIN",
        (true, false) => " · BTL",
        (false, true) => " · BIN",
        (false, false) => "",
    }
}

/// 将文档、加载状态及资源摘要反映到底栏。
pub(crate) fn update_status(
    workspace: Option<Res<Workspace>>,
    document: Option<Res<StageDocument>>,
    phase: Res<WorkspacePhase>,
    stage: Res<StagePhase>,
    report: Res<WorkspaceReport>,
    session: Res<EditSession>,
    mut texts: ParamSet<(
        Query<&mut Text, With<DocumentStatus>>,
        Query<&mut Text, With<ReportStatus>>,
    )>,
) {
    if phase.is_changed()
        || stage.is_changed()
        || session.is_changed()
        || workspace.as_ref().is_some_and(|value| value.is_changed())
        || document.as_ref().is_some_and(|value| value.is_changed())
    {
        let status = match (*phase, *stage, workspace.as_deref(), document.as_deref()) {
            (WorkspacePhase::Preparing, _, _, _) => "正在扫描工作区…".to_owned(),
            (WorkspacePhase::Failed, _, _, _) => "工作区不可用".to_owned(),
            (WorkspacePhase::Empty, _, _, _) => "未打开工作区".to_owned(),
            (_, StagePhase::Preparing, _, _) => "正在加载场景…".to_owned(),
            (_, _, Some(workspace), Some(document)) => {
                let files = pending_files(document.btl_dirty(), document.bin_dirty());
                if let Some(error) = session.problem() {
                    format!("编辑未完成  ·  {error}{files}")
                } else if document.has_unverified() {
                    let feedback = document.save_feedback().unwrap_or("请重试保存");
                    format!("保存待核实{files}  ·  {feedback}")
                } else if let Some(feedback) = document.save_feedback() {
                    format!("保存未完成{files}  ·  {feedback}")
                } else {
                    let terrain_writable = if document.embedded_terrain {
                        document.btl_saveable
                    } else {
                        document.bin_saveable
                    };
                    let state =
                        document_state(document.dirty(), document.btl_saveable, terrain_writable);
                    let master = &document.btl.master;
                    format!(
                        "{state}{files}  ·  {}  ·  {}  ·  {}×{}",
                        workspace.name,
                        document.label(),
                        master.map_width,
                        master.map_height
                    )
                }
            }
            (_, _, Some(workspace), None) => format!("{}  ·  未打开场景", workspace.name),
            _ => "未打开场景".to_owned(),
        };
        if let Ok(mut text) = texts.p0().single_mut()
            && text.0 != status
        {
            text.0 = status;
        }
    }

    if report.is_changed() {
        let label = match (report.errors.len(), report.warnings.len()) {
            (0, 0) => "资源报告".to_owned(),
            (0, warnings) => format!("资源报告 · {warnings} 条警告"),
            (errors, 0) => format!("资源报告 · {errors} 个错误"),
            (errors, warnings) => format!("资源报告 · {errors} 个错误 / {warnings} 条警告"),
        };
        if let Ok(mut text) = texts.p1().single_mut()
            && text.0 != label
        {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 部分成功后只提示未确认的那一个文件。
    #[test]
    fn only_pending_files_are_listed() {
        assert_eq!(pending_files(false, false), "");
        assert_eq!(pending_files(true, false), " · BTL");
        assert_eq!(pending_files(false, true), " · BIN");
        assert_eq!(pending_files(true, true), " · BTL、BIN");
    }

    /// 未保存修改优先显示，未修改时分别区分两类文件的写权限。
    #[test]
    fn document_state_prioritizes_unsaved_changes_and_distinguishes_read_only() {
        assert_eq!(document_state(true, true, false), "有未保存修改");
        assert_eq!(document_state(false, false, false), "只读");
        assert_eq!(document_state(false, false, true), "部分只读");
        assert_eq!(document_state(false, true, false), "部分只读");
        assert_eq!(document_state(false, true, true), "无未保存修改");
    }
}
