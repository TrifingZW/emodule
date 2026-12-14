//! 直接依附于地块的对象实例及其可编辑字段。

use bevy::prelude::*;

use crate::wc4::{
    bin::Bin,
    btl::Btl,
    numeric::{Field, Number, field},
    tile::tile_index,
};

/// 直接依附于地块的对象类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AttachmentKind {
    /// 城市。
    City,
    /// 军队。
    Army,
    /// 陷阱。
    Pitfall,
    /// 援军。
    Reinforcement,
    /// 空袭。
    AirRaid,
    /// 兵种放置。
    ArmyPlacement,
    /// 首都。
    Capital,
}

impl AttachmentKind {
    /// 全部类别，顺序即检查器中的分组顺序。
    pub(crate) const ALL: [Self; 7] = [
        Self::City,
        Self::Army,
        Self::Pitfall,
        Self::Reinforcement,
        Self::AirRaid,
        Self::ArmyPlacement,
        Self::Capital,
    ];

    /// 返回面向用户的类别名称。
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::City => "City",
            Self::Army => "Army",
            Self::Pitfall => "Pitfall",
            Self::Reinforcement => "Reinforcement",
            Self::AirRaid => "Air Raid",
            Self::ArmyPlacement => "Army Placement",
            Self::Capital => "Capital",
        }
    }
}

/// 依附实例在原始数据列表中的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Attachment {
    /// 对象类别。
    pub(crate) kind: AttachmentKind,
    /// 在该类别列表中的下标。
    pub(crate) index: usize,
}

impl Attachment {
    /// 返回实例在类别内的序号（从 1 开始）。
    pub(crate) const fn ordinal(self) -> usize {
        self.index + 1
    }

    /// 从原始记录读取字段，未定义的字段和缺失的记录返回 `None`。
    fn number(self, btl: &Btl, field: usize) -> Option<Number> {
        let field = self.kind.layout().fields.get(field)?;
        (field.read)(btl, self.index)
    }
}

/// 列出指定地块的实例，按类别分组并保留原向量下标。
pub(crate) fn attachments_at(btl: &Btl, bin: &Bin, grid: IVec2) -> Vec<Attachment> {
    let Some(world) = tile_index(btl, bin, grid) else {
        return Vec::new();
    };

    let mut attachments = Vec::new();
    for kind in AttachmentKind::ALL {
        let layout = kind.layout();
        for index in 0..(layout.len)(btl) {
            if (layout.coordinate)(btl, index) == Some(world) {
                attachments.push(Attachment {
                    kind,
                    index,
                });
            }
        }
    }
    attachments
}

/// 返回类别的可编辑字段名称。
pub(crate) fn field_names(kind: AttachmentKind) -> &'static [&'static str] {
    kind.layout().names
}

/// 读取已定位实例的实存值。
#[cfg(test)]
pub(crate) fn field_value(btl: &Btl, attachment: Attachment, field: usize) -> Option<i32> {
    Some(attachment.number(btl, field)?.value)
}

/// 按原下标复核实例仍在目标格，禁止改用同格的其他实例。
pub(super) fn number_at(
    btl: &Btl,
    bin: &Bin,
    grid: IVec2,
    attachment: Attachment,
    field: usize,
) -> Option<Number> {
    let world = tile_index(btl, bin, grid)?;
    if (attachment.kind.layout().coordinate)(btl, attachment.index)? != world {
        return None;
    }
    attachment.number(btl, field)
}

/// 写入已定位实例的字段，越界输入限制到类型边界。
pub(crate) fn set_field_value(
    btl: &mut Btl,
    attachment: Attachment,
    field: usize,
    value: i32,
) -> bool {
    let Some(field) = attachment.kind.layout().fields.get(field) else {
        return false;
    };
    (field.write)(btl, attachment.index, value).is_some()
}

/// 同一类别的枚举、坐标复核与读写均使用同一原始向量。
struct Layout {
    len: fn(&Btl) -> usize,
    coordinate: fn(&Btl, usize) -> Option<i32>,
    names: &'static [&'static str],
    fields: &'static [Field<Btl>],
}

/// 声明顺序即字段下标，坐标只参与定位。
macro_rules! layout {
    ($list:ident { $( $name:literal: $member:ident ),* $(,)? }) => {{
        const LAYOUT: Layout = Layout {
            len: |btl| btl.$list.len(),
            coordinate: |btl, index| Some(btl.$list.get(index)?.coordinate.into()),
            names: &[$($name),*],
            fields: &[$(field!($list.$member)),*],
        };
        &LAYOUT
    }};
}

impl AttachmentKind {
    /// 返回类别的固定记录布局；首都仅参与定位。
    fn layout(self) -> &'static Layout {
        match self {
            Self::City => layout!(city_vec {
                "Name": name,
                "Level": level,
                "Appearance": appearance,
                "Landmark": landmark,
                "Wonder": wonder,
                "Reward Type": reward_type,
                "Reward Quantity": reward_quantity,
                "Hatred": hatred,
                "Stronghold": stronghold,
                "Trigger Event": trigger_event,
                "Transport Ship": transport_ship,
                "Flame Type": flame_type,
                "Duration Rounds": duration_rounds,
                "Anti Air Weapon": anti_air_weapon,
                "Anti Air Weapon Range": anti_air_weapon_range,
                "Factory": factory,
                "Technology": technology,
                "Supply Station": supply_station,
                "Aviation": aviation,
                "Missile": missile,
                "Nuclear Bomb": nuclear_bomb,
            }),
            Self::Army => layout!(army_vec {
                "Arms": arms,
                "Level": level,
                "Organization": organization,
                "Direction": direction,
                "Mobility": mobility,
                "Construction Rounds": construction_rounds,
                "Arms Experience": arms_experience,
                "Health Bonus": health_bonus,
                "Current Health": current_health,
                "Max Health": max_health,
                "Commander": commander,
                "Rank": rank,
                "Title": title,
                "Badge One": badge_one,
                "Badge Two": badge_two,
                "Badge Three": badge_three,
                "Skill Level 1": skill_level_1,
                "Skill Level 2": skill_level_2,
                "Skill Level 3": skill_level_3,
                "Skill Level 4": skill_level_4,
                "Skill Level 5": skill_level_5,
                "Stronghold": stronghold,
                "Policy": policy,
                "Transport Ship": transport_ship,
                "Hatred": hatred,
                "Move Target": move_target,
                "Behavior Plan": behavior_plan,
                "Change Rounds": change_rounds,
                "Morale": morale,
                "Morale Duration Rounds": morale_duration_rounds,
                "Trigger Event": trigger_event,
                "Shield Flag": shield_flag,
                "Minimum Defense Distance": minimum_defense_distance,
                "Ribbon 1": ribbon1,
                "Ribbon 2": ribbon2,
                "Ribbon 3": ribbon3,
            }),
            Self::Pitfall => layout!(pitfall_vec {
                "Affiliated Legion": affiliated_legion,
                "Trap Organization": trap_organization,
                "Trap Health": trap_health,
            }),
            Self::Reinforcement => layout!(reinforcement_vec {
                "Unit Type": unit_type,
                "Level": level,
                "Organization": organization,
                "Transport Ship": transport_ship,
                "Policy": policy,
                "General": general,
                "Rank": rank,
                "Title": title,
                "Skill Level 1": skill_level1,
                "Skill Level 2": skill_level2,
                "Skill Level 3": skill_level3,
                "Skill Level 4": skill_level4,
                "Skill Level 5": skill_level5,
                "Medal 1": medal1,
                "Medal 2": medal2,
                "Medal 3": medal3,
                "Affiliated Country": affiliated_country,
                "Explosion Round": explosion_round,
                "Badge 1": badge1,
                "Badge 2": badge2,
                "Badge 3": badge3,
                "Ribbon 1": ribbon1,
                "Ribbon 2": ribbon2,
                "Ribbon 3": ribbon3,
            }),
            Self::AirRaid => layout!(air_raid_vec {
                "Unit Type": unit_type,
                "Elite Unit Type": elite_unit_type,
                "Ammunition": ammunition,
                "Legion": legion,
                "Round": round,
            }),
            Self::ArmyPlacement => layout!(army_placement_vec {
                "Direction": direction,
                "Id": id,
                "Transport Ship": transport_ship,
            }),
            Self::Capital => layout!(capital_vec {}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wc4::{
        bin::{BinInfo, Topography},
        btl_data::{AirRaid, Army, ArmyPlacement, Capital, City, Master, Pitfall, Reinforcement},
    };

    const WIDTH: i32 = 4;

    /// 构造铺满地形的世界。
    fn bin(width: i32, height: i32) -> Bin {
        let count = usize::try_from(width * height).unwrap();

        Bin {
            info: BinInfo {
                width,
                height,
                ..default()
            },
            topographies: vec![Topography::default(); count],
            trailing: Vec::new(),
        }
    }

    /// 每类各有一个实例，均位于世界下标 5。
    fn btl() -> Btl {
        Btl {
            master: Master {
                map_width: WIDTH,
                map_height: 4,
                ..default()
            },
            city_vec: vec![City {
                coordinate: 5,
                ..default()
            }],
            army_vec: vec![Army {
                coordinate: 5,
                ..default()
            }],
            pitfall_vec: vec![Pitfall {
                coordinate: 5,
                ..default()
            }],
            reinforcement_vec: vec![Reinforcement {
                coordinate: 5,
                ..default()
            }],
            air_raid_vec: vec![AirRaid {
                coordinate: 5,
                ..default()
            }],
            army_placement_vec: vec![ArmyPlacement {
                coordinate: 5,
                ..default()
            }],
            capital_vec: vec![Capital {
                coordinate: 5,
                ..default()
            }],
            ..default()
        }
    }

    #[test]
    fn attachments_at_lists_every_kind_on_the_tile() {
        let btl = btl();
        let bin = bin(WIDTH, 4);

        let attachments = attachments_at(&btl, &bin, IVec2::new(1, 1));
        let kinds = attachments.iter().map(|attachment| attachment.kind).collect::<Vec<_>>();

        assert_eq!(kinds, AttachmentKind::ALL);
        assert!(attachments.iter().all(|attachment| attachment.index == 0));
    }

    #[test]
    fn attachments_at_ignores_other_tiles_and_missing_topography() {
        let btl = btl();
        let mut bin = bin(WIDTH, 4);

        assert!(attachments_at(&btl, &bin, IVec2::new(2, 1)).is_empty());
        assert!(attachments_at(&btl, &bin, IVec2::new(-1, 0)).is_empty());
        assert!(attachments_at(&btl, &bin, IVec2::new(WIDTH, 0)).is_empty());
        bin.topographies.truncate(5);
        assert!(attachments_at(&btl, &bin, IVec2::new(1, 1)).is_empty());
    }

    #[test]
    fn every_named_field_round_trips() {
        let bin = bin(WIDTH, 4);
        for kind in AttachmentKind::ALL {
            let mut btl = btl();
            let attachment = Attachment {
                kind,
                index: 0,
            };

            for field in 0..field_names(kind).len() {
                let grid = IVec2::new(1, 1);
                assert!(number_at(&btl, &bin, grid, attachment, field).is_some());
                assert!(number_at(&btl, &bin, IVec2::ZERO, attachment, field).is_none());
                assert!(set_field_value(&mut btl, attachment, field, 7));
                assert_eq!(field_value(&btl, attachment, field), Some(7));
                assert_eq!(number_at(&btl, &bin, grid, attachment, field).unwrap().value, 7);
            }
        }
    }

    #[test]
    fn set_field_value_clamps_to_the_field_range() {
        let mut btl = btl();
        let attachment = Attachment {
            kind: AttachmentKind::City,
            index: 0,
        };

        assert!(set_field_value(&mut btl, attachment, 1, 999));
        assert_eq!(field_value(&btl, attachment, 1), Some(i32::from(u8::MAX)));
    }

    #[test]
    fn unknown_fields_and_instances_are_rejected() {
        let mut btl = btl();
        let attachment = Attachment {
            kind: AttachmentKind::City,
            index: 0,
        };
        let missing = Attachment {
            kind: AttachmentKind::City,
            index: 9,
        };

        assert_eq!(field_value(&btl, attachment, 99), None);
        assert!(!set_field_value(&mut btl, attachment, 99, 1));
        assert_eq!(field_value(&btl, missing, 0), None);
        assert!(!set_field_value(&mut btl, missing, 0, 1));
    }

    #[test]
    fn capital_has_no_editable_fields() {
        let mut btl = btl();
        let attachment = Attachment {
            kind: AttachmentKind::Capital,
            index: 0,
        };
        assert!(field_names(attachment.kind).is_empty());
        assert_eq!(field_value(&btl, attachment, 0), None);
        assert!(!set_field_value(&mut btl, attachment, 0, 7));
    }
}
