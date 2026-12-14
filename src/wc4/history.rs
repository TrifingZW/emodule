//! 单文档的字段编辑历史。手势预览不占用已提交的步骤。

use std::collections::VecDeque;

use crate::wc4::edit::Change;

const MAX_STEPS: usize = 256;

/// 已应用的前缀可撤销，剩余后缀可重做。
#[derive(Default)]
pub(crate) struct History {
    steps: VecDeque<Change>,
    applied: usize,
    /// 手势号和从起值到当前实值的净变化。
    active: Option<(u64, Change)>,
}

impl History {
    /// 仅记录已成功写入的新输入。不同手势、字段或不连续的写入另起一步。
    pub(crate) fn record(&mut self, gesture: u64, mut change: Change) {
        if change.before == change.after {
            return;
        }

        if let Some((id, previous)) = self.active
            && id == gesture
            && previous.epoch == change.epoch
            && previous.target == change.target
            && previous.after == change.before
        {
            change.before = previous.before;
        } else {
            self.finish();
        }

        // 回到起值后无需恢复，后续实改也会从同一起值开始。
        self.active = (change.before != change.after).then_some((gesture, change));
    }

    /// 只有提交净变化时才替换重做分支。
    pub(crate) fn finish(&mut self) {
        let Some((_, change)) = self.active.take() else {
            return;
        };
        self.steps.truncate(self.applied);
        if self.steps.len() == MAX_STEPS {
            self.steps.pop_front();
        }
        self.steps.push_back(change);
        self.applied = self.steps.len();
    }

    /// 返回恢复手势起值的变更，恢复失败时仍可重试。
    pub(crate) fn cancel_candidate(&self) -> Option<Change> {
        self.active.map(|(_, change)| change.reversed())
    }

    /// 恢复成功或无需恢复时丢弃手势，保留原有历史。
    pub(crate) fn cancelled(&mut self) {
        self.active = None;
    }

    /// 手势结束后，返回已反向的撤销候选。
    pub(crate) fn undo_candidate(&self) -> Option<Change> {
        (self.active.is_none() && self.applied > 0).then(|| self.steps[self.applied - 1].reversed())
    }

    /// 手势结束后，返回正向的重做候选。
    pub(crate) fn redo_candidate(&self) -> Option<Change> {
        (self.active.is_none() && self.applied < self.steps.len()).then(|| self.steps[self.applied])
    }

    /// 仅在撤销写入成功后退一步。
    pub(crate) fn undone(&mut self) {
        if self.undo_candidate().is_some() {
            self.applied -= 1;
        }
    }

    /// 仅在重做写入成功后进一步。
    pub(crate) fn redone(&mut self) {
        if self.redo_candidate().is_some() {
            self.applied += 1;
        }
    }

    /// 当前手势若有净变化，提交后即可撤销。
    pub(crate) fn can_undo(&self) -> bool {
        self.active.is_some() || self.undo_candidate().is_some()
    }

    /// 按当前手势提交后的状态判断能否重做。
    pub(crate) fn can_redo(&self) -> bool {
        self.redo_candidate().is_some()
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::IVec2;

    use super::History;
    use crate::wc4::{
        attachments::{Attachment, AttachmentKind},
        edit::{Change, Target},
    };

    fn change(before: i32, after: i32) -> Change {
        Change {
            epoch: 1,
            target: Target::Tile {
                grid: IVec2::ZERO,
                field: 0,
            },
            before,
            after,
        }
    }

    fn city(index: usize) -> Target {
        Target::Attachment {
            grid: IVec2::ZERO,
            attachment: Attachment {
                kind: AttachmentKind::City,
                index,
            },
            field: 0,
        }
    }

    #[test]
    fn long_drag_commits_once_and_replays_both_directions() {
        let mut history = History::default();
        for value in 1..=1000 {
            history.record(7, change(value - 1, value));
        }
        assert!(history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.cancel_candidate(), Some(change(1000, 0)));
        assert_eq!(history.undo_candidate(), None);

        history.finish();
        history.finish();
        assert_eq!(history.cancel_candidate(), None);
        assert_eq!(history.undo_candidate(), Some(change(1000, 0)));
        history.undone();
        assert!(!history.can_undo());
        assert_eq!(history.redo_candidate(), Some(change(0, 1000)));
        history.redone();
        assert!(!history.can_redo());
        assert_eq!(history.undo_candidate(), Some(change(1000, 0)));
    }

    #[test]
    fn merge_requires_matching_gesture_epoch_target_and_source_value() {
        let first = change(0, 1);
        let next = change(1, 2);
        let other_grid = Target::Tile {
            grid: IVec2::X,
            field: 0,
        };
        let other_field = Target::Tile {
            grid: IVec2::ZERO,
            field: 1,
        };
        for (gesture, second) in [
            (2, next),
            (
                1,
                Change {
                    epoch: 2,
                    ..next
                },
            ),
            (
                1,
                Change {
                    target: other_grid,
                    ..next
                },
            ),
            (
                1,
                Change {
                    target: other_field,
                    ..next
                },
            ),
            (
                1,
                Change {
                    target: city(0),
                    ..next
                },
            ),
            (1, change(3, 4)),
        ] {
            let mut history = History::default();
            history.record(1, first);
            history.record(gesture, second);
            assert_eq!(history.cancel_candidate(), Some(second.reversed()));
            history.cancelled();
            assert_eq!(history.undo_candidate(), Some(first.reversed()));
        }
    }

    #[test]
    fn attachment_instances_on_the_same_tile_are_distinct() {
        let mut history = History::default();
        let first = Change {
            target: city(0),
            ..change(0, 1)
        };
        let second = Change {
            target: city(1),
            ..change(1, 2)
        };
        history.record(1, first);
        history.record(1, second);
        history.finish();
        assert_eq!(history.undo_candidate(), Some(second.reversed()));
        history.undone();
        assert_eq!(history.undo_candidate(), Some(first.reversed()));
    }

    #[test]
    fn failed_replays_are_retryable_and_cancelling_restores_redo() {
        let mut history = History::default();
        history.record(1, change(0, 1));
        history.finish();
        for _ in 0..2 {
            assert_eq!(history.undo_candidate(), Some(change(1, 0)));
        }
        history.undone();

        history.record(2, change(0, -1));
        history.record(2, change(-1, -2));
        for _ in 0..2 {
            assert_eq!(history.cancel_candidate(), Some(change(-2, 0)));
            assert!(history.can_undo());
            assert!(!history.can_redo());
        }
        history.cancelled();
        history.cancelled();
        assert_eq!(history.cancel_candidate(), None);
        assert!(!history.can_undo());
        assert!(history.can_redo());
        for _ in 0..2 {
            assert_eq!(history.redo_candidate(), Some(change(0, 1)));
        }
        history.redone();
        assert_eq!(history.undo_candidate(), Some(change(1, 0)));
    }

    #[test]
    fn no_op_and_return_to_origin_preserve_redo() {
        let mut history = History::default();
        history.record(1, change(0, 1));
        history.finish();
        history.undone();
        history.record(2, change(0, 0));
        history.finish();
        assert!(history.can_redo());

        history.record(3, change(0, i32::MIN));
        history.record(3, change(i32::MIN, i32::MAX));
        history.record(3, change(i32::MAX, 0));
        assert_eq!(history.cancel_candidate(), None);
        assert!(!history.can_undo());
        assert!(history.can_redo());
        history.finish();
        assert_eq!(history.redo_candidate(), Some(change(0, 1)));
    }

    #[test]
    fn committing_after_undo_replaces_only_the_redo_suffix() {
        let mut history = History::default();
        for value in 0..3 {
            history.record(1, change(value, value + 1));
            history.finish();
        }
        history.undone();
        history.undone();
        history.record(2, change(1, 9));
        history.finish();
        assert!(!history.can_redo());
        assert_eq!(history.undo_candidate(), Some(change(9, 1)));
        history.undone();
        assert_eq!(history.undo_candidate(), Some(change(1, 0)));
        assert_eq!(history.redo_candidate(), Some(change(1, 9)));
        history.redone();
        assert_eq!(history.redo_candidate(), None);
    }

    #[test]
    fn only_the_latest_256_steps_survive_eviction() {
        let mut history = History::default();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        for value in 0..257 {
            history.record(0, change(value, value + 1));
            history.finish();
        }
        for value in (1..257).rev() {
            assert_eq!(history.undo_candidate(), Some(change(value + 1, value)));
            history.undone();
        }
        assert_eq!(history.undo_candidate(), None);
        assert!(!history.can_undo());
        for value in 1..257 {
            assert_eq!(history.redo_candidate(), Some(change(value, value + 1)));
            history.redone();
        }
        assert_eq!(history.redo_candidate(), None);
        assert!(!history.can_redo());
    }
}
