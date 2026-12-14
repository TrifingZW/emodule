//! 固定布局字段的定位、输入规划和双向应用。

use bevy::prelude::IVec2;

use crate::wc4::{
    attachments::{self, Attachment},
    bin::Bin,
    btl::Btl,
    document::StageDocument,
    numeric::Number,
    tile,
};

/// 文档内的字段键。坐标使用场景格，依附实例使用原向量下标。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Target {
    /// 地块的地形、省份或归属字段。
    Tile {
        grid: IVec2,
        field: usize,
    },
    /// 指定格上某个依附实例的字段。
    Attachment {
        grid: IVec2,
        attachment: Attachment,
        field: usize,
    },
}

impl Target {
    /// 是否存储在地形视图中，与地形是否内嵌无关。
    pub(crate) fn is_terrain(self) -> bool {
        matches!(self, Self::Tile { field, .. } if tile::is_terrain(field))
    }

    /// 按当前布局复核坐标、实例及字段，读取实值和类型范围。
    fn number(self, btl: &Btl, bin: &Bin) -> Option<Number> {
        match self {
            Self::Tile {
                grid,
                field,
            } => tile::number(btl, bin, grid, field),
            Self::Attachment {
                grid,
                attachment,
                field,
            } => attachments::number_at(btl, bin, grid, attachment, field),
        }
    }
}

/// 同一代文档中一次字段变更的实存值。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Change {
    /// 规划时的文档代次。
    pub(crate) epoch: u64,
    /// 固定布局字段键。
    pub(crate) target: Target,
    /// 应用前必须匹配的源值。
    pub(crate) before: i32,
    /// 应用后应精确存储的值。
    pub(crate) after: i32,
}

impl Change {
    /// 交换源值与目标值，保留文档代次和字段身份。
    pub(crate) const fn reversed(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
            ..self
        }
    }
}

/// 读取当前实值；只读字段仍可回显，定位失败返回 `None`。
pub(crate) fn value(doc: &StageDocument, target: Target) -> Option<i32> {
    Some(target.number(&doc.btl, &doc.bin)?.value)
}

/// 目标存在且对应数据可无损保存时才允许编辑。
pub(crate) fn writable(doc: &StageDocument, target: Target) -> bool {
    Access::current(doc).preflight(&doc.btl, &doc.bin, doc.epoch, target).is_ok()
}

/// 规划新输入，仅在钳制后的值不同于实值时返回变更。
pub(crate) fn plan(
    doc: &StageDocument,
    epoch: u64,
    target: Target,
    value: i32,
) -> Result<Option<Change>, &'static str> {
    Access::current(doc).plan(&doc.btl, &doc.bin, epoch, target, value)
}

/// 复核并精确应用一次变更，不推进历史、保存点或修订。
pub(crate) fn apply(doc: &mut StageDocument, change: Change) -> Result<(), &'static str> {
    Access::current(doc).apply(&mut doc.btl, &mut doc.bin, change)
}

/// 单次操作的代次与写权限，不跨规划和应用缓存。
#[derive(Clone, Copy)]
struct Access {
    epoch: u64,
    scene: bool,
    terrain: bool,
}

impl Access {
    /// 文档加载时已将内嵌地形的保存能力映射为场景的保存能力。
    fn current(doc: &StageDocument) -> Self {
        Self {
            epoch: doc.epoch,
            scene: doc.btl_saveable,
            terrain: doc.bin_saveable,
        }
    }

    /// 规划和回放均以当前文档为准，不能沿用旧会话的授权。
    fn preflight(
        self,
        btl: &Btl,
        bin: &Bin,
        epoch: u64,
        target: Target,
    ) -> Result<Number, &'static str> {
        if self.epoch != epoch {
            return Err("编辑请求所属的文档已过期");
        }
        let allowed = if target.is_terrain() {
            self.terrain
        } else {
            self.scene
        };
        if !allowed {
            return Err("该字段所属的文件只读");
        }
        target.number(btl, bin).ok_or("字段、坐标或依附实例无效")
    }

    /// 仅新输入可以按存储类型钳制。
    fn plan(
        self,
        btl: &Btl,
        bin: &Bin,
        epoch: u64,
        target: Target,
        value: i32,
    ) -> Result<Option<Change>, &'static str> {
        let field = self.preflight(btl, bin, epoch, target)?;
        let before = field.value;
        let after = field.clamp(value);
        Ok((before != after).then_some(Change {
            epoch,
            target,
            before,
            after,
        }))
    }

    /// 写入前复验源值与目标范围，失败时不修改任何记录。
    fn apply(self, btl: &mut Btl, bin: &mut Bin, change: Change) -> Result<(), &'static str> {
        let Change {
            epoch,
            target,
            before,
            after,
        } = change;
        let field = self.preflight(btl, bin, epoch, target)?;
        if field.value != before {
            return Err("字段当前值与预期源值不符");
        }
        if before == after {
            return Err("变更前后值相同");
        }
        if !field.accepts(after) {
            return Err("目标值超出字段可表示范围");
        }

        let written = match target {
            Target::Tile {
                grid,
                field,
            } => tile::set_tile_field(btl, bin, grid, field, after),
            Target::Attachment {
                attachment,
                field,
                ..
            } => attachments::set_field_value(btl, attachment, field, after),
        };
        written.then_some(()).ok_or("字段写入失败")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wc4::{
        attachments::AttachmentKind,
        bin::{BinInfo, Topography},
        btl_data::{Capital, City, Master},
    };

    const ACCESS: Access = Access {
        epoch: 7,
        scene: true,
        terrain: true,
    };
    const GRID: IVec2 = IVec2::new(1, 0);

    /// 场景下标 1 对应世界下标 6，原向量的第 0 项在相邻格。
    fn scene() -> (Btl, Bin) {
        let btl = Btl {
            master: Master {
                map_capture_x: 1,
                map_capture_y: 1,
                map_width: 2,
                map_height: 1,
                ..Default::default()
            },
            province_vec: vec![0; 2],
            belong_vec: vec![0; 2],
            city_vec: vec![
                City {
                    coordinate: 5,
                    level: 1,
                    ..Default::default()
                },
                City {
                    coordinate: 6,
                    level: 2,
                    ..Default::default()
                },
                City {
                    coordinate: 6,
                    level: 3,
                    ..Default::default()
                },
            ],
            capital_vec: vec![Capital {
                coordinate: 6,
                ..Default::default()
            }],
            ..Default::default()
        };
        let bin = Bin {
            info: BinInfo {
                width: 4,
                height: 2,
                ..Default::default()
            },
            topographies: vec![Topography::default(); 8],
            ..Default::default()
        };
        (btl, bin)
    }

    /// 目标场景格上的地块字段。
    fn tile(field: usize) -> Target {
        Target::Tile {
            grid: GRID,
            field,
        }
    }

    /// 用原始城市下标指定等级字段。
    fn city(index: usize) -> Target {
        Target::Attachment {
            grid: GRID,
            attachment: Attachment {
                kind: AttachmentKind::City,
                index,
            },
            field: 1,
        }
    }

    /// 从可写文档规划一次实改。
    fn change(btl: &Btl, bin: &Bin, target: Target, input: i32) -> Change {
        ACCESS.plan(btl, bin, ACCESS.epoch, target, input).unwrap().unwrap()
    }

    #[test]
    fn planning_saturates_once_and_repeated_input_is_a_no_op() {
        let (mut btl, mut bin) = scene();
        let target = tile(0);
        let edit = change(&btl, &bin, target, 300);
        assert_eq!((edit.before, edit.after), (0, 255));
        assert_eq!(bin.topographies[6].r#type, 0);
        ACCESS.apply(&mut btl, &mut bin, edit).unwrap();
        assert_eq!(bin.topographies[6].r#type, 255);
        assert_eq!(ACCESS.plan(&btl, &bin, ACCESS.epoch, target, 300), Ok(None));
        assert!(ACCESS.apply(&mut btl, &mut bin, edit).is_err());
        assert_eq!(edit.reversed().reversed(), edit);
        ACCESS.apply(&mut btl, &mut bin, edit.reversed()).unwrap();
        assert_eq!(bin.topographies[6].r#type, 0);
    }

    #[test]
    fn permissions_follow_the_field_and_are_rechecked_on_apply() {
        let (mut btl, mut bin) = scene();
        let scene_only = Access {
            terrain: false,
            ..ACCESS
        };
        let terrain_only = Access {
            scene: false,
            ..ACCESS
        };
        for target in [tile(0), tile(11), tile(12), tile(13), city(1)] {
            let terrain = matches!(
                target,
                Target::Tile {
                    field: 0..12,
                    ..
                }
            );
            assert_eq!(target.is_terrain(), terrain);
            let (allowed, denied) = if terrain {
                (terrain_only, scene_only)
            } else {
                (scene_only, terrain_only)
            };
            let edit = allowed.plan(&btl, &bin, ACCESS.epoch, target, 9).unwrap().unwrap();
            assert!(denied.plan(&btl, &bin, ACCESS.epoch, target, 9).is_err());
            assert!(denied.apply(&mut btl, &mut bin, edit).is_err());
            assert_eq!(target.number(&btl, &bin).unwrap().value, edit.before);
            allowed.apply(&mut btl, &mut bin, edit).unwrap();
            assert!(denied.apply(&mut btl, &mut bin, edit.reversed()).is_err());
            assert_eq!(target.number(&btl, &bin).unwrap().value, 9);
        }
        assert!(!tile(usize::MAX).is_terrain());
    }

    #[test]
    fn stale_epoch_source_conflicts_and_inexact_replay_never_write() {
        let (mut btl, mut bin) = scene();
        let edit = change(&btl, &bin, tile(2), -300);
        assert_eq!(edit.after, -128);
        let next = Access {
            epoch: ACCESS.epoch + 1,
            ..ACCESS
        };
        assert!(next.plan(&btl, &bin, edit.epoch, edit.target, 1).is_err());
        assert!(next.apply(&mut btl, &mut bin, edit).is_err());
        for invalid in [
            Change {
                before: 1,
                ..edit
            },
            Change {
                after: 128,
                ..edit
            },
            Change {
                after: -129,
                ..edit
            },
            Change {
                after: edit.before,
                ..edit
            },
        ] {
            assert!(ACCESS.apply(&mut btl, &mut bin, invalid).is_err());
            assert_eq!(bin.topographies[6].x, 0);
        }
        ACCESS.apply(&mut btl, &mut bin, edit).unwrap();
        let invalid_undo = Change {
            before: 999,
            ..edit
        }
        .reversed();
        assert!(ACCESS.apply(&mut btl, &mut bin, invalid_undo).is_err());
        assert_eq!(bin.topographies[6].x, -128);
    }

    #[test]
    fn same_kind_instances_on_one_tile_replay_independently() {
        let (mut btl, mut bin) = scene();
        let first = change(&btl, &bin, city(1), 300);
        let second = change(&btl, &bin, city(2), 7);
        assert_ne!(first.target, second.target);
        assert_eq!((first.before, first.after), (2, 255));
        assert_eq!(second.before, 3);
        ACCESS.apply(&mut btl, &mut bin, first).unwrap();
        ACCESS.apply(&mut btl, &mut bin, second).unwrap();
        ACCESS.apply(&mut btl, &mut bin, first.reversed()).unwrap();
        assert_eq!(btl.city_vec[0].level, 1);
        assert_eq!(btl.city_vec[1].level, 2);
        assert_eq!(btl.city_vec[2].level, 7);
        ACCESS.apply(&mut btl, &mut bin, second.reversed()).unwrap();
        assert_eq!(btl.city_vec[2].level, 3);
    }

    #[test]
    fn invalid_or_moved_instances_are_not_retargeted() {
        let (mut btl, mut bin) = scene();
        let capital = Target::Attachment {
            grid: GRID,
            attachment: Attachment {
                kind: AttachmentKind::Capital,
                index: 0,
            },
            field: 0,
        };
        for target in [city(0), city(3), capital, tile(14)] {
            assert!(target.number(&btl, &bin).is_none());
            assert!(ACCESS.plan(&btl, &bin, ACCESS.epoch, target, 4).is_err());
            let invalid = Change {
                epoch: ACCESS.epoch,
                target,
                before: 1,
                after: 4,
            };
            assert!(ACCESS.apply(&mut btl, &mut bin, invalid).is_err());
        }
        let edit = change(&btl, &bin, city(1), 10);
        btl.city_vec[1].coordinate = 5;
        assert!(ACCESS.apply(&mut btl, &mut bin, edit).is_err());
        assert_eq!(btl.city_vec[1].level, 2);
        assert_eq!(btl.city_vec[2].level, 3);
    }

    #[test]
    fn replay_rechecks_scene_arrays_and_terrain_presence() {
        let (mut btl, mut bin) = scene();
        let province = change(&btl, &bin, tile(12), 42);
        let belong = change(&btl, &bin, tile(13), 5);
        let level = change(&btl, &bin, city(1), 4);
        btl.province_vec.pop();
        assert!(ACCESS.apply(&mut btl, &mut bin, province).is_err());
        bin.topographies.truncate(6);
        assert!(ACCESS.apply(&mut btl, &mut bin, belong).is_err());
        assert!(ACCESS.apply(&mut btl, &mut bin, level).is_err());
        assert_eq!(btl.belong_vec[1], 0);
        assert_eq!(btl.city_vec[1].level, 2);
    }
}
