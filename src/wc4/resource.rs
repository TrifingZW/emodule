//! WC4 Workspace 级资源与编辑器回退资源。

use std::collections::HashMap;

use bevy::{
    image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
};

use crate::{
    wc4::config::{CityNames, ImageInfo},
    workspace::catalog::MapCatalog,
};

/// 图集中单张图片的像素区域与锚点。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageFrame {
    /// 左上角 X。
    pub(crate) x: f32,
    /// 左上角 Y。
    pub(crate) y: f32,
    /// 宽度。
    pub(crate) width: f32,
    /// 高度。
    pub(crate) height: f32,
    /// 锚点 X。
    pub(crate) anchor_x: f32,
    /// 锚点 Y。
    pub(crate) anchor_y: f32,
}

impl ImageFrame {
    /// 从图集配置构造图片帧。
    pub(crate) fn from_info(info: &ImageInfo) -> Self {
        Self {
            x: info.x as f32,
            y: info.y as f32,
            width: info.w as f32,
            height: info.h as f32,
            anchor_x: info.refx as f32,
            anchor_y: info.refy as f32,
        }
    }

    /// 返回图片相对于所在网格中心的偏移。
    pub(crate) fn center_offset(self) -> Vec2 {
        Vec2::new(self.width / 2.0 - self.anchor_x, -self.height / 2.0 + self.anchor_y)
    }

    /// 返回图片在纹理中的区域。
    pub(crate) fn rect(self) -> Rect {
        Rect::new(self.x, self.y, self.x + self.width, self.y + self.height)
    }

    /// 返回图片在纹理中的 UV 范围。
    pub(crate) fn uv(self, texture_size: Vec2) -> [Vec2; 2] {
        [
            Vec2::new(self.x, self.y) / texture_size,
            Vec2::new(self.x + self.width, self.y + self.height) / texture_size,
        ]
    }

    /// 校验图片帧位于纹理范围内。
    pub(crate) fn is_valid(self, texture_size: Vec2) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && self.x >= 0.0
            && self.y >= 0.0
            && self.x + self.width <= texture_size.x
            && self.y + self.height <= texture_size.y
    }
}

/// 已准备完成的图集。
#[derive(Clone)]
pub(crate) struct Atlas {
    /// 图集纹理。
    pub(crate) image: Handle<Image>,
    /// 地形类型与变体编号到帧的查找表。
    pub(crate) terrain_frames: HashMap<(i32, i32), ImageFrame>,
    /// 纹理尺寸。
    pub(crate) texture_size: Vec2,
}

/// 已准备完成的独立纹理。
#[derive(Clone)]
pub(crate) struct TextureImage {
    /// 纹理。
    pub(crate) image: Handle<Image>,
    /// 尺寸。
    pub(crate) size: Vec2,
}

/// 按名称取帧的精灵图集。
#[derive(Clone)]
pub(crate) struct SpriteSheet {
    /// 图集纹理。
    pub(crate) image: Handle<Image>,
    /// 图片名称到帧的查找表。
    pub(crate) frames: HashMap<String, ImageFrame>,
}

/// 城市精灵类别。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum CityKind {
    /// 普通城市。
    Building,
    /// 奇观/首都。
    Capital,
}

/// 城市图集键。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct CityKey {
    /// 类别。
    pub(crate) kind: CityKind,
    /// 等级或奇观编号。
    pub(crate) level: u8,
    /// 外观编号。
    pub(crate) appearance: u8,
}

/// Workspace 级游戏资源。
#[derive(Resource)]
pub(crate) struct Wc4Assets {
    /// 地形图集。
    pub(crate) terrain: Atlas,
    /// 植被图集。
    pub(crate) plant: Option<Atlas>,
    /// 建筑图集。
    pub(crate) buildings: Option<Atlas>,
    /// 军队旗帜图集。
    pub(crate) flags: Option<SpriteSheet>,
    /// 战斗界面图集，提供军队圆环等装饰。
    pub(crate) battle: Option<SpriteSheet>,
    /// 城市外观帧。
    pub(crate) city_frames: HashMap<CityKey, ImageFrame>,
    /// 城市名称。
    pub(crate) city_names: CityNames,
    /// 地图表。
    pub(crate) maps: MapCatalog,
    /// MOD 提供的陆地底图。
    pub(crate) land: Option<TextureImage>,
    /// MOD 提供的海洋底图。
    pub(crate) sea: Option<TextureImage>,
}

/// 释放当前 Workspace 独占的图片资源，并移除资源本身。
///
/// 必须在引用这些图片的材质释放之后调用。
pub(crate) fn dispose_workspace_assets(world: &mut World) {
    let Some(Wc4Assets {
        terrain,
        plant,
        buildings,
        flags,
        battle,
        land,
        sea,
        ..
    }) = world.remove_resource::<Wc4Assets>()
    else {
        return;
    };
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
        return;
    };

    images.remove(&terrain.image);
    for atlas in [plant, buildings].into_iter().flatten() {
        images.remove(&atlas.image);
    }
    for sheet in [flags, battle].into_iter().flatten() {
        images.remove(&sheet.image);
    }
    for texture in [land, sea].into_iter().flatten() {
        images.remove(&texture.image);
    }
}

/// 编辑器自带的回退图片。
#[derive(Resource)]
pub(crate) struct EditorFallback {
    /// 陆地底图。
    pub(crate) land: Handle<Image>,
    /// 海洋底图。
    pub(crate) sea: Handle<Image>,
    /// 地块光标。
    pub(crate) cursor: Handle<Image>,
}

/// 加载编辑器回退图片。
pub(crate) fn load_editor_fallback(mut commands: Commands, asset_server: Res<AssetServer>) {
    let land = asset_server
        .load_builder()
        .with_settings(|settings: &mut ImageLoaderSettings| {
            settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load("fallback/map_land.png");

    commands.insert_resource(EditorFallback {
        land,
        sea: asset_server.load("fallback/map_sea.png"),
        cursor: asset_server.load("fallback/cursor.png"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas(image: Handle<Image>) -> Atlas {
        Atlas {
            image,
            terrain_frames: HashMap::new(),
            texture_size: Vec2::ONE,
        }
    }

    fn sheet(image: Handle<Image>) -> SpriteSheet {
        SpriteSheet {
            image,
            frames: HashMap::new(),
        }
    }

    #[test]
    fn disposes_workspace_images() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let (terrain, plant, land, flags, battle) = {
            let mut images = world.resource_mut::<Assets<Image>>();
            (
                images.add(Image::default()),
                images.add(Image::default()),
                images.add(Image::default()),
                images.add(Image::default()),
                images.add(Image::default()),
            )
        };
        world.insert_resource(Wc4Assets {
            terrain: atlas(terrain.clone()),
            plant: Some(atlas(plant.clone())),
            buildings: None,
            flags: Some(sheet(flags.clone())),
            battle: Some(sheet(battle.clone())),
            city_frames: HashMap::new(),
            city_names: CityNames::default(),
            maps: MapCatalog::default(),
            land: Some(TextureImage {
                image: land.clone(),
                size: Vec2::ONE,
            }),
            sea: None,
        });

        dispose_workspace_assets(&mut world);

        assert!(world.get_resource::<Wc4Assets>().is_none());
        let images = world.resource::<Assets<Image>>();
        assert!(images.get(&terrain).is_none());
        assert!(images.get(&plant).is_none());
        assert!(images.get(&flags).is_none());
        assert!(images.get(&battle).is_none());
        assert!(images.get(&land).is_none());
    }
}
