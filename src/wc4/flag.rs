//! 国家旗帜令牌渲染。
//!
//! 令牌由原版国旗帧与国家色圆环组成，独立于具体地图对象；军队等实体可以在
//! 任意世界坐标复用该渲染，并统一获得视角缩放补偿。

use bevy::prelude::*;

use crate::{
    camera::{MapCamera, view_scale},
    wc4::{
        btl_data::Country,
        grid::GRID_HEIGHT,
        resource::{ImageFrame, SpriteSheet, Wc4Assets},
    },
};

/// 令牌圆环使用的帧名称。
const RING_FRAME: &str = "army_hp.png";
/// 圆环纹理中可见圆环相对整帧的缩放比例。
const RING_FRAME_RATIO: f32 = 66.0 / 46.0;
/// 令牌基础直径（世界像素），对应原版旗帜帧最大边长的一半。
const BASE_TOKEN_SIZE: f32 = 27.0;
/// 圆环相对旗帜外圈的留白（像素）。
const RING_MARGIN: f32 = 4.0;
/// 旗帜相对圆环的深度偏移。
const FLAG_Z_OFFSET: f32 = 0.0001;
/// 令牌缩放后的最大世界尺寸，以地块的较小跨度作为上限。
const MAX_TOKEN_WORLD_SIZE: f32 = GRID_HEIGHT;

/// 标记国家旗帜令牌实体。
#[derive(Component, Clone, Copy, PartialEq)]
pub(crate) struct FlagToken {
    /// 未缩放时令牌的最大外径。
    base_size: f32,
}

/// 旗帜令牌渲染所需的图集。
#[derive(Clone, Copy)]
pub(crate) struct FlagTokenAssets<'a> {
    /// 国家旗帜图集。
    flags: Option<&'a SpriteSheet>,
    /// 战斗界面图集，提供令牌圆环。
    battle: Option<&'a SpriteSheet>,
}

impl<'a> FlagTokenAssets<'a> {
    /// 从 Workspace 资源中提取令牌图集。
    pub(crate) fn new(assets: &'a Wc4Assets) -> Self {
        Self {
            flags: assets.flags.as_ref(),
            battle: assets.battle.as_ref(),
        }
    }
}

/// 单面旗帜令牌的渲染实体所需组件。
pub(crate) type FlagTokenBundle = (FlagToken, Sprite, Transform, ChildOf);

/// 构建指定位置的国家旗帜令牌实体。
///
/// 只有存在归属国家时才生成令牌；无归属时不生成任何实体。
/// 有归属但缺少旗帜帧时只生成圆环，缺少圆环帧时只生成旗帜。
pub(crate) fn flag_token_bundles(
    assets: FlagTokenAssets,
    owner: Option<&Country>,
    position: Vec2,
    z: f32,
    root: Entity,
) -> Vec<FlagTokenBundle> {
    let Some(owner) = owner else {
        return Vec::new();
    };
    let flag = assets.flags.and_then(|flags| {
        country_flag_name(owner.country)
            .and_then(|name| flags.frames.get(&name).map(|frame| (flags, frame)))
    });
    let flag_size = flag.map(|(_, frame)| fitted_size(frame, BASE_TOKEN_SIZE));
    let ring =
        assets.battle.and_then(|battle| battle.frames.get(RING_FRAME).map(|frame| (battle, frame)));
    let token_size = match (ring, flag_size) {
        (Some(_), Some(size)) => size.max_element() + RING_MARGIN,
        (Some(_), None) => BASE_TOKEN_SIZE + RING_MARGIN,
        (None, Some(size)) => size.max_element(),
        (None, None) => return Vec::new(),
    };
    let token = FlagToken {
        base_size: token_size,
    };
    let mut bundles = Vec::with_capacity(2);

    if let Some((battle, frame)) = ring {
        let size = Vec2::splat(token_size * RING_FRAME_RATIO);

        bundles.push((
            token,
            sprite(battle, frame, country_sprite_color(owner), size),
            Transform::from_xyz(position.x, position.y, z),
            ChildOf(root),
        ));
    }

    if let Some((flags, frame)) = flag {
        let size = fitted_size(frame, BASE_TOKEN_SIZE);

        bundles.push((
            token,
            sprite(flags, frame, Color::WHITE, size),
            Transform::from_xyz(position.x, position.y, z + FLAG_Z_OFFSET),
            ChildOf(root),
        ));
    }

    bundles
}

/// 按最大边长缩放帧，保持宽高比并容纳在指定直径内。
fn fitted_size(frame: &ImageFrame, diameter: f32) -> Vec2 {
    let size = Vec2::new(frame.width, frame.height);
    let longest = size.max_element();

    if longest > 0.0 {
        size * (diameter / longest)
    } else {
        Vec2::splat(diameter)
    }
}

/// 按视角缩放旗帜令牌，保持与城市名称一致的屏幕可读尺寸。
///
/// 令牌最大只放大到单个地块的尺寸，避免远景下覆盖多个地块。
pub(crate) fn update_flag_token_scale(
    camera: Single<&Projection, With<MapCamera>>,
    mut tokens: Query<(&FlagToken, &mut Transform)>,
) {
    let Projection::Orthographic(orthographic) = camera.into_inner() else {
        return;
    };

    for (token, mut transform) in &mut tokens {
        transform.scale = Vec3::splat(token_scale(orthographic.scale, token.base_size));
    }
}

/// 返回令牌在指定正交缩放下的缩放值，并限制最大世界尺寸不超过地块。
fn token_scale(orthographic_scale: f32, base_size: f32) -> f32 {
    let scale = view_scale(orthographic_scale);

    if base_size.is_finite() && base_size > 0.0 {
        scale.min(MAX_TOKEN_WORLD_SIZE / base_size)
    } else {
        scale
    }
}

/// 构建使用指定显示尺寸的精灵。
fn sprite(sheet: &SpriteSheet, frame: &ImageFrame, color: Color, size: Vec2) -> Sprite {
    Sprite {
        image: sheet.image.clone(),
        rect: Some(frame.rect()),
        custom_size: Some(size),
        color,
        ..default()
    }
}

/// 返回国家旗帜帧名称。
fn country_flag_name(country: i32) -> Option<String> {
    (country > 0).then(|| format!("flag_{country}.png"))
}

/// 返回国家在地图令牌上的颜色。
///
/// 地皮颜色是适合叠加地形的低饱和色，令牌圆环使用同一色相的高饱和版本，
/// 与游戏内旗帜外圈的颜色一致。
fn country_sprite_color(country: &Country) -> Color {
    let [red, green, blue] = [country.r8, country.g8, country.b8];
    let min = red.min(green).min(blue);
    let max = red.max(green).max(blue);

    if max == min {
        return Color::srgba_u8(red, green, blue, country.a8);
    }

    let scale = 255.0 / f32::from(max - min);
    let channel = |value: u8| (f32::from(value - min) * scale).round() as u8;

    Color::srgba_u8(channel(red), channel(green), channel(blue), country.a8)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn country_flag_names_ignore_invalid_ids() {
        assert_eq!(country_flag_name(5).as_deref(), Some("flag_5.png"));
        assert!(country_flag_name(0).is_none());
        assert!(country_flag_name(-1).is_none());
    }

    #[test]
    fn country_sprite_color_uses_the_saturated_country_accent() {
        let color = country_sprite_color(&country(180, 255, 220)).to_srgba();

        assert!(color.red.abs() < 0.01);
        assert!((color.green - 1.0).abs() < 0.01);
        assert!((color.blue - 136.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn builds_ring_and_flag_for_a_known_country() {
        let flags = sheet("flag_5.png");
        let battle = sheet(RING_FRAME);
        let assets = FlagTokenAssets {
            flags: Some(&flags),
            battle: Some(&battle),
        };

        let bundles = flag_token_bundles(
            assets,
            Some(&country(180, 255, 220)),
            Vec2::ZERO,
            1.0,
            Entity::PLACEHOLDER,
        );

        assert_eq!(bundles.len(), 2);
        assert!(bundles.iter().all(|(token, ..)| {
            (token.base_size - (BASE_TOKEN_SIZE + RING_MARGIN)).abs() < 1e-3
        }));

        let flag_size = bundles[1].1.custom_size.unwrap();
        assert!((flag_size.max_element() - BASE_TOKEN_SIZE).abs() < 1e-3);

        let ring_size = bundles[0].1.custom_size.unwrap();
        let expected = (BASE_TOKEN_SIZE + RING_MARGIN) * RING_FRAME_RATIO;
        assert!((ring_size.x - expected).abs() < 1e-3);
    }

    #[test]
    fn token_scale_is_capped_at_tile_size() {
        let base = BASE_TOKEN_SIZE + RING_MARGIN;

        assert_eq!(token_scale(0.5, base), 1.0);
        assert_eq!(token_scale(1.0, base), 1.0);

        let capped = token_scale(64.0, base);
        assert!((capped - MAX_TOKEN_WORLD_SIZE / base).abs() < 1e-4);
        assert!((base * capped - MAX_TOKEN_WORLD_SIZE).abs() < 1e-3);

        assert_eq!(token_scale(4.0, 10.0), 4.0);
        assert_eq!(token_scale(4.0, 0.0), 4.0);
        assert_eq!(token_scale(f32::NAN, base), 1.0);
    }

    #[test]
    fn falls_back_to_the_ring_without_flags() {
        let battle = sheet(RING_FRAME);
        let assets = FlagTokenAssets {
            flags: None,
            battle: Some(&battle),
        };

        let bundles = flag_token_bundles(
            assets,
            Some(&country(180, 255, 220)),
            Vec2::ZERO,
            1.0,
            Entity::PLACEHOLDER,
        );

        assert_eq!(bundles.len(), 1);
    }

    #[test]
    fn skips_ownerless_tokens() {
        let flags = sheet("flag_5.png");
        let battle = sheet(RING_FRAME);
        let assets = FlagTokenAssets {
            flags: Some(&flags),
            battle: Some(&battle),
        };

        assert!(flag_token_bundles(assets, None, Vec2::ZERO, 1.0, Entity::PLACEHOLDER).is_empty());
    }

    #[test]
    fn skips_everything_without_atlases() {
        let assets = FlagTokenAssets {
            flags: None,
            battle: None,
        };

        assert!(
            flag_token_bundles(
                assets,
                Some(&country(180, 255, 220)),
                Vec2::ZERO,
                1.0,
                Entity::PLACEHOLDER
            )
            .is_empty()
        );
    }

    fn country(r8: u8, g8: u8, b8: u8) -> Country {
        Country {
            country: 5,
            r8,
            g8,
            b8,
            a8: u8::MAX,
            ..default()
        }
    }

    fn sheet(name: &str) -> SpriteSheet {
        let mut frames = HashMap::new();
        frames.insert(
            name.to_owned(),
            ImageFrame {
                x: 0.0,
                y: 0.0,
                width: 52.0,
                height: 54.0,
                anchor_x: 0.0,
                anchor_y: 0.0,
            },
        );

        SpriteSheet {
            image: Handle::default(),
            frames,
        }
    }
}
