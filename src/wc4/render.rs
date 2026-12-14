//! WC4 六边形地图渲染。

use std::collections::{HashMap, HashSet};

use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::Image,
    mesh::{Indices, Mesh, Mesh2d, MeshTag, PrimitiveTopology},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat},
    shader::ShaderRef,
    sprite::SpriteImageMode,
    sprite_render::{AlphaMode2d, Material2d, MeshMaterial2d},
};

use crate::{
    camera::{CameraZoom, MAX_ZOOM, MIN_ZOOM, MapCamera, MapViewport, view_scale},
    font::EditorFont,
    state::SelectedTile,
    wc4::{
        attachments::{self, Attachment, AttachmentKind},
        bin::Bin,
        btl::Btl,
        btl_data::{Army, City, Country},
        document::StageDocument,
        edit::{Change, Target},
        flag::{FlagTokenAssets, FlagTokenBundle, flag_token_bundles},
        grid::{
            GRID_HEIGHT, GRID_WIDTH, cursor_to_grid, grid_to_world, grid_world_size, index_to_grid,
        },
        owner::{OwnerEdit, TileOwners},
        resource::{Atlas, CityKey, CityKind, EditorFallback, ImageFrame, TextureImage, Wc4Assets},
        tile::{grid_position, tile_field_names, tile_summary, water_at},
    },
    workspace::{CityNamesRevision, EditorSettings},
};

/// 陆地底图的深度。
const Z_LAND_BASE: f32 = -10.0;
/// 海洋底图的深度。
const Z_SEA_BASE: f32 = -9.0;
/// 城市精灵的深度。
const Z_CITY: f32 = 5.0;
/// 军队旗帜令牌的深度。
const Z_ARMY: f32 = 6.0;
/// 选中地块标记的深度。
const Z_TILE_SELECTION: f32 = 10.0;
/// 地块指示图标的深度。
const Z_TILE_CURSOR: f32 = 11.0;
/// 相邻行的深度间隔，保证行优先的稳定排序。
const Z_ROW_BIAS: f32 = 0.001;
/// 相邻列的深度间隔，用于解决同一行内的排序。
const Z_COLUMN_BIAS: f32 = 0.000_001;
/// 地形层（基础 > 装饰 A > 装饰 B）的相对深度。
const Z_TILE_LAYERS: [f32; 3] = [3.0, 2.0, 1.0];
/// 网格覆盖层的深度。
pub(crate) const Z_GRID: f32 = 4.5;
/// 国界覆盖层的深度。
pub(crate) const Z_COUNTRY_BOUNDARIES: f32 = 4.6;
/// 省界覆盖层的深度。
pub(crate) const Z_PROVINCE_BOUNDARIES: f32 = 4.75;
/// 城市名称与城市精灵的距离。
const CITY_LABEL_OFFSET: f32 = 50.0;
/// 城市名称的字号（逻辑像素）。
const CITY_LABEL_FONT_SIZE: f32 = 16.0;
/// 开启远景隐藏后，超过该缩放级别隐藏城市名称，避免标签互相遮挡。
const CITY_LABEL_MAX_ZOOM: f32 = 6.0;
/// 相机取景时在地图四周保留的边距。
const CAMERA_FIT_MARGIN: f32 = 1.08;

/// 地形图集着色器路径。
const INSTANCE_SHADER_PATH: &str = "shaders/automatic_instancing.wesl";
/// 陆地底图着色器路径。
const LAND_BASE_SHADER_PATH: &str = "shaders/land_base.wesl";
/// 海洋遮罩着色器路径。
const SEA_SHADER_PATH: &str = "shaders/land_sea.wesl";

/// 选中标记的着色。
const SELECTION_TINT: Color = Color::srgb(1.0, 0.78, 0.25);

/// 标记 WC4 地图已经生成。
#[derive(Resource)]
pub(crate) struct Wc4MapSpawned;

/// 等待 UI 布局完成后执行相机取景。
#[derive(Resource)]
pub(crate) struct PendingCameraFit;

/// 当前场景所有地图实体的根节点。
#[derive(Component)]
pub(crate) struct StageRoot;

/// 标记城市名称文本。
#[derive(Component)]
pub(crate) struct CityName;

/// 城市实体承担的渲染部分。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CityPart {
    /// 城市外观精灵。
    Sprite,
    /// 城市名称文本。
    Label,
}

/// 标记城市精灵或名称实体。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CityObject {
    /// 城市在 `Btl::city_vec` 中的下标。
    pub(crate) index: usize,
    /// 实体承担的渲染部分。
    pub(crate) part: CityPart,
}

/// 标记跟随鼠标的地块指示图标。
#[derive(Component)]
pub(crate) struct TileCursor;

/// 标记当前选中地块的图标。
#[derive(Component)]
pub(crate) struct SelectionMarker;

/// 标记属于某个地块的渲染实体。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TileObject {
    /// 所属地块的网格坐标。
    pub(crate) grid: IVec2,
}

/// 标记某支军队的渲染实体。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArmyObject {
    /// 军队所在的地块坐标。
    pub(crate) grid: IVec2,
}

/// 待重建渲染的图层集合，按文档代次合并。
#[derive(Resource, Default)]
pub(crate) struct DirtyTiles {
    /// 待刷项所属的文档代次；旧代次的重建结果直接丢弃。
    epoch: Option<u64>,
    /// 需要重建地形网格的地块。
    tiles: HashSet<IVec2>,
    /// 需要刷新城市精灵的地块。
    city_sprites: HashSet<IVec2>,
    /// 需要刷新城市名称的地块。
    city_labels: HashSet<IVec2>,
    /// 需要重建旗帜令牌的地块。
    armies: HashSet<IVec2>,
    /// 地块遮罩是否需要更新。
    mask: bool,
    /// 省界是否需要重建。
    province_boundaries: bool,
    /// 国界是否需要重建。
    country_boundaries: bool,
}

/// 一次按代次取出的待刷图层。
struct DirtyBatch {
    tiles: HashSet<IVec2>,
    city_sprites: HashSet<IVec2>,
    city_labels: HashSet<IVec2>,
    armies: HashSet<IVec2>,
    mask: bool,
}

impl DirtyBatch {
    /// 没有任何实际待刷项时跳过资源计算。
    fn is_empty(&self) -> bool {
        !self.mask
            && self.tiles.is_empty()
            && self.city_sprites.is_empty()
            && self.city_labels.is_empty()
            && self.armies.is_empty()
    }
}

impl DirtyTiles {
    /// 清空全部待刷项与代次。
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// 省界系统取用本次代次的省界待刷标记；旧代次直接丢弃。
    pub(crate) fn take_province_boundaries(&mut self, epoch: u64) -> bool {
        self.current(epoch) && std::mem::take(&mut self.province_boundaries)
    }

    /// 国界系统取用本次代次的国界待刷标记；旧代次直接丢弃。
    pub(crate) fn take_country_boundaries(&mut self, epoch: u64) -> bool {
        self.current(epoch) && std::mem::take(&mut self.country_boundaries)
    }

    /// 接受已写入的变更；新代次丢弃旧待刷项，旧代次直接拒绝。
    fn accept(&mut self, epoch: u64) -> bool {
        match self.epoch {
            Some(current) if current == epoch => true,
            Some(current) if epoch > current => {
                self.clear();
                self.epoch = Some(epoch);
                true
            }
            Some(_) => false,
            None => {
                self.epoch = Some(epoch);
                true
            }
        }
    }

    /// 判断待刷项是否属于当前代次；过期项整体清空。
    fn current(&mut self, epoch: u64) -> bool {
        match self.epoch {
            Some(current) if current == epoch => true,
            Some(_) => {
                self.clear();
                false
            }
            None if self.is_empty() => false,
            None => {
                self.epoch = Some(epoch);
                true
            }
        }
    }

    /// 取走本代次全部图层，边界标记留给各自系统。
    fn take(&mut self, epoch: u64) -> Option<DirtyBatch> {
        if !self.current(epoch) {
            return None;
        }

        let batch = DirtyBatch {
            tiles: std::mem::take(&mut self.tiles),
            city_sprites: std::mem::take(&mut self.city_sprites),
            city_labels: std::mem::take(&mut self.city_labels),
            armies: std::mem::take(&mut self.armies),
            mask: std::mem::take(&mut self.mask),
        };

        (!batch.is_empty()).then_some(batch)
    }

    /// 是否存在任何待刷项。
    fn is_empty(&self) -> bool {
        !self.mask
            && !self.province_boundaries
            && !self.country_boundaries
            && self.tiles.is_empty()
            && self.city_sprites.is_empty()
            && self.city_labels.is_empty()
            && self.armies.is_empty()
    }

    fn mark_tile(&mut self, grid: IVec2) {
        self.tiles.insert(grid);
    }

    fn mark_city_sprite(&mut self, grid: IVec2) {
        self.city_sprites.insert(grid);
    }

    fn mark_city_label(&mut self, grid: IVec2) {
        self.city_labels.insert(grid);
    }

    fn mark_army(&mut self, grid: IVec2) {
        self.armies.insert(grid);
    }

    fn mark_mask(&mut self) {
        self.mask = true;
    }

    fn mark_province_boundaries(&mut self) {
        self.province_boundaries = true;
    }

    fn mark_country_boundaries(&mut self) {
        self.country_boundaries = true;
    }
}

/// 按一次已写入的变更登记需要重建的图层。
///
/// 读取当前实值复核 `after`，旧代次或已被后续变更覆盖的请求不会产生范围。
/// 地形、偏移与装饰只影响本格；水陆翻转另外影响遮罩与国界；省份与归属
/// 通过写入前后的归属解析差分覆盖远端继承格。
pub(crate) fn mark_change(dirty: &mut DirtyTiles, change: Change, btl: &Btl, bin: &Bin) {
    if change.before == change.after || !stores(btl, bin, change.target, change.after) {
        return;
    }
    if !dirty.accept(change.epoch) {
        return;
    }

    match change.target {
        Target::Tile {
            grid,
            field,
        } => mark_tile_change(dirty, grid, field, change.before, change.after, btl, bin),
        Target::Attachment {
            grid,
            attachment,
            field,
        } => mark_attachment_change(dirty, grid, attachment, field),
    }
}

/// 按名称定位固定布局字段，避免在刷新逻辑中复制字段序号。
fn field_index(names: &[&str], label: &str) -> Option<usize> {
    names.iter().position(|name| *name == label)
}

/// 确认变更后的值已实际存储在当前文档中。
fn stores(btl: &Btl, bin: &Bin, target: Target, value: i32) -> bool {
    match target {
        Target::Tile {
            grid,
            field,
        } => crate::wc4::tile::tile_field_value(btl, bin, grid, field) == Some(value),
        Target::Attachment {
            grid,
            attachment,
            field,
        } => attachments::number_at(btl, bin, grid, attachment, field)
            .is_some_and(|number| number.value == value),
    }
}

/// 地块字段的视觉影响范围。
fn mark_tile_change(
    dirty: &mut DirtyTiles,
    grid: IVec2,
    field: usize,
    before: i32,
    after: i32,
    btl: &Btl,
    bin: &Bin,
) {
    let names = tile_field_names();

    if Some(field) == field_index(names, "Terrain") {
        dirty.mark_tile(grid);
        // 只有水陆状态翻转才改变遮罩、海岸与国界依赖。
        if (before == 1) != (after == 1) {
            dirty.mark_mask();
            dirty.mark_country_boundaries();
        }
    } else if Some(field) == field_index(names, "Province") {
        dirty.mark_province_boundaries();
        if let Some(edit) = OwnerEdit::province(grid, before) {
            mark_owner_diff(dirty, btl, bin, edit);
        }
    } else if Some(field) == field_index(names, "Belong") {
        if let Some(edit) = OwnerEdit::belong(grid, before) {
            mark_owner_diff(dirty, btl, bin, edit);
        }
    } else if crate::wc4::tile::is_terrain(field) {
        dirty.mark_tile(grid);
    } else {
        // 未知场景字段无法判定依赖时保守刷新本格与两类边界。
        dirty.mark_tile(grid);
        dirty.mark_mask();
        dirty.mark_province_boundaries();
        dirty.mark_country_boundaries();
    }
}

/// 用写入前后的归属解析差分覆盖直接改变与远端继承的地块。
fn mark_owner_diff(dirty: &mut DirtyTiles, btl: &Btl, bin: &Bin, edit: OwnerEdit) {
    let before = TileOwners::resolve_with(btl, bin, Some(edit));
    let after = TileOwners::resolve(btl, bin);
    let changed = before.changed(&after);

    if changed.is_empty() {
        return;
    }

    dirty.mark_mask();
    dirty.mark_country_boundaries();
    for grid in changed {
        dirty.mark_tile(grid);
        dirty.mark_army(grid);
    }
}

/// 依附对象的视觉影响范围；未参与渲染的字段不触发任何刷新。
fn mark_attachment_change(
    dirty: &mut DirtyTiles,
    grid: IVec2,
    attachment: Attachment,
    field: usize,
) {
    if attachment.kind != AttachmentKind::City {
        return;
    }

    let names = attachments::field_names(AttachmentKind::City);
    if Some(field) == field_index(names, "Name") {
        dirty.mark_city_label(grid);
    } else if ["Level", "Appearance", "Wonder"]
        .iter()
        .any(|label| Some(field) == field_index(names, label))
    {
        dirty.mark_city_sprite(grid);
    }
}

/// 场景级渲染资源。
#[derive(Resource)]
pub(crate) struct Wc4Render {
    /// 当前场景的实体根。
    pub(crate) root: Entity,
    /// 地形材质。
    terrain_materials: TileMaterials,
    /// 第二套地形材质。
    plant_materials: Option<TileMaterials>,
    /// 地块遮罩纹理，RGB 为国家配色、alpha 标记陆地。
    tile_mask: Option<Handle<Image>>,
    /// 当前场景创建的网格，切换场景时释放。
    meshes: Vec<Handle<Mesh>>,
    /// 当前场景创建的地形材质，切换场景时释放。
    instance_materials: Vec<Handle<InstanceMaterial>>,
    /// 当前场景创建的底图材质，切换场景时释放。
    land_materials: Vec<Handle<LandBaseMaterial>>,
    /// 当前场景创建的海洋材质，切换场景时释放。
    sea_materials: Vec<Handle<SeaMaterial>>,
}

/// 释放当前场景独占的渲染资源，并从世界中移除渲染状态。
///
/// 必须在场景实体销毁后调用；Workspace 级图集纹理由
/// [`crate::wc4::resource::dispose_workspace_assets`] 负责。
pub(crate) fn dispose_render(world: &mut World) {
    let Some(Wc4Render {
        meshes,
        instance_materials,
        land_materials,
        sea_materials,
        tile_mask,
        ..
    }) = world.remove_resource::<Wc4Render>()
    else {
        return;
    };

    if let Some(mut assets) = world.get_resource_mut::<Assets<Mesh>>() {
        for handle in meshes {
            assets.remove(&handle);
        }
    }
    if let Some(mut assets) = world.get_resource_mut::<Assets<InstanceMaterial>>() {
        for handle in instance_materials {
            assets.remove(&handle);
        }
    }
    if let Some(mut assets) = world.get_resource_mut::<Assets<LandBaseMaterial>>() {
        for handle in land_materials {
            assets.remove(&handle);
        }
    }
    if let Some(mut assets) = world.get_resource_mut::<Assets<SeaMaterial>>() {
        for handle in sea_materials {
            assets.remove(&handle);
        }
    }
    if let (Some(mask), Some(mut images)) = (tile_mask, world.get_resource_mut::<Assets<Image>>()) {
        images.remove(&mask);
    }
}

/// 单个地形网格实体所需的组件。
type TileBundle =
    (TileObject, Mesh2d, MeshMaterial2d<InstanceMaterial>, MeshTag, Transform, ChildOf);

/// 一层地形的网格批次。
type TileBatch = Vec<TileBundle>;

/// 生成地块实体所需的场景数据。
#[derive(Clone, Copy)]
struct TileScene<'a> {
    /// 场景数据。
    btl: &'a Btl,
    /// 世界地形数据。
    bin: &'a Bin,
    /// 地图区域内的地块归属国家。
    owners: &'a TileOwners,
}

/// 地块图集的材质集合。
struct TileMaterials {
    /// 无归属地块使用的材质。
    neutral: Handle<InstanceMaterial>,
    /// 按归属值索引的国家材质。
    countries: Vec<Handle<InstanceMaterial>>,
}

impl TileMaterials {
    /// 按国家融合色表创建材质。
    fn by_country(
        image: Handle<Image>,
        tints: &[Vec4],
        materials: &mut Assets<InstanceMaterial>,
    ) -> Self {
        let neutral = materials.add(InstanceMaterial {
            image: image.clone(),
            tint: Vec4::ONE,
        });
        let countries = tints
            .iter()
            .map(|&tint| {
                materials.add(InstanceMaterial {
                    image: image.clone(),
                    tint,
                })
            })
            .collect();

        Self {
            neutral,
            countries,
        }
    }

    /// 返回地块使用的材质。
    fn handle(&self, belong: Option<u8>) -> &Handle<InstanceMaterial> {
        belong.and_then(|belong| self.countries.get(usize::from(belong))).unwrap_or(&self.neutral)
    }

    /// 收集该集合创建的全部材质句柄。
    fn collect_handles(&self, handles: &mut Vec<Handle<InstanceMaterial>>) {
        handles.push(self.neutral.clone());
        handles.extend(self.countries.iter().cloned());
    }
}

/// 地图渲染所需的资源集合。
#[derive(SystemParam)]
pub(crate) struct MapAssets<'w> {
    /// 网格资源。
    meshes: ResMut<'w, Assets<Mesh>>,
    /// 纹理资源。
    images: ResMut<'w, Assets<Image>>,
    /// 地形材质资源。
    instance_materials: ResMut<'w, Assets<InstanceMaterial>>,
    /// 海洋材质资源。
    sea_materials: ResMut<'w, Assets<SeaMaterial>>,
    /// 陆地底图材质资源。
    land_materials: ResMut<'w, Assets<LandBaseMaterial>>,
}

/// 生成 WC4 地图实体。
pub(crate) fn spawn_wc4_map(
    mut commands: Commands,
    document: Option<Res<StageDocument>>,
    assets: Option<Res<Wc4Assets>>,
    fallback: Option<Res<EditorFallback>>,
    font: Res<EditorFont>,
    mut map_assets: MapAssets,
) {
    let (Some(document), Some(assets), Some(fallback)) = (document, assets, fallback) else {
        return;
    };

    // 所有编辑器回退图片就绪后才生成地图。
    if map_assets.images.get(&fallback.cursor).is_none() {
        return;
    }

    let land = assets.land.clone().or_else(|| {
        map_assets.images.get(&fallback.land).map(|image| TextureImage {
            image: fallback.land.clone(),
            size: Vec2::new(image.width() as f32, image.height() as f32),
        })
    });
    let sea = assets.sea.clone().or_else(|| {
        map_assets.images.get(&fallback.sea).map(|_| TextureImage {
            image: fallback.sea.clone(),
            size: Vec2::ZERO,
        })
    });

    let (Some(land), Some(sea)) = (land, sea) else {
        return;
    };

    let owners = TileOwners::resolve(&document.btl, &document.bin);
    let tints = country_tints(&document.btl);
    let terrain_materials = TileMaterials::by_country(
        assets.terrain.image.clone(),
        &tints,
        &mut map_assets.instance_materials,
    );
    let plant_materials = assets.plant.as_ref().map(|plant| {
        TileMaterials::by_country(plant.image.clone(), &tints, &mut map_assets.instance_materials)
    });
    let mut instance_materials = Vec::new();
    terrain_materials.collect_handles(&mut instance_materials);
    if let Some(materials) = &plant_materials {
        materials.collect_handles(&mut instance_materials);
    }

    let tile_mask = build_tile_mask(&document.btl, &document.bin, &owners, &mut map_assets.images);
    let root = commands.spawn((StageRoot, Transform::default(), Visibility::default())).id();
    let mut meshes = Vec::new();
    let mut land_materials = Vec::new();
    let mut sea_materials = Vec::new();

    if let Some(mask) = &tile_mask {
        if let Some((mesh, material)) = spawn_land_base(
            &mut commands,
            &document.btl,
            &land,
            mask.clone(),
            root,
            &mut map_assets.meshes,
            &mut map_assets.land_materials,
        ) {
            meshes.push(mesh);
            land_materials.push(material);
        }
        if let Some((mesh, material)) = spawn_sea_base(
            &mut commands,
            &document.btl,
            &sea,
            mask.clone(),
            root,
            &mut map_assets.meshes,
            &mut map_assets.sea_materials,
        ) {
            meshes.push(mesh);
            sea_materials.push(material);
        }
    } else {
        warn!("WC4 地块遮罩尺寸无效，已跳过地皮染色与海洋层");
    }

    let scene = TileScene {
        btl: &document.btl,
        bin: &document.bin,
        owners: &owners,
    };
    let terrain_batch = tile_batch(
        &scene,
        &assets.terrain,
        &terrain_materials,
        root,
        &mut map_assets.meshes,
        &mut meshes,
    );
    let plant_batch = assets
        .plant
        .as_ref()
        .zip(plant_materials.as_ref())
        .map(|(atlas, materials)| {
            tile_batch(&scene, atlas, materials, root, &mut map_assets.meshes, &mut meshes)
        })
        .unwrap_or_default();
    let tile_count = terrain_batch.len() + plant_batch.len();

    commands.spawn_batch(terrain_batch);
    commands.spawn_batch(plant_batch);

    spawn_cities(&mut commands, &document, &assets, &font, root);
    spawn_armies(&mut commands, &document, &assets, &owners, root);
    commands.spawn((
        TileCursor,
        ChildOf(root),
        Sprite::from_image(fallback.cursor.clone()),
        Transform::from_xyz(0.0, 0.0, Z_TILE_CURSOR),
        Visibility::Hidden,
    ));
    commands.spawn((
        SelectionMarker,
        ChildOf(root),
        Sprite {
            image: fallback.cursor.clone(),
            color: SELECTION_TINT,
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, Z_TILE_SELECTION),
        Visibility::Hidden,
    ));

    info!(
        "WC4 地图已生成: {}×{}，{} 个地形网格，{} 个城市，{} 支军队，{} 个国家，{} 个有归属地块",
        document.btl.master.map_width,
        document.btl.master.map_height,
        tile_count,
        document.btl.city_vec.len(),
        document.btl.army_vec.len(),
        document.btl.country_vec.len(),
        owners.owned()
    );

    commands.insert_resource(Wc4Render {
        root,
        terrain_materials,
        plant_materials,
        tile_mask,
        meshes,
        instance_materials,
        land_materials,
        sea_materials,
    });

    commands.insert_resource(PendingCameraFit);
    commands.insert_resource(Wc4MapSpawned);
}

/// 在 UI 布局完成后取景到当前地图。
pub(crate) fn fit_pending_camera(
    pending: Option<Res<PendingCameraFit>>,
    document: Option<Res<StageDocument>>,
    window: Single<&Window>,
    viewports: Query<(&ComputedNode, &UiGlobalTransform), With<MapViewport>>,
    camera: Single<(&mut Transform, &mut Projection, &mut CameraZoom), With<MapCamera>>,
    mut commands: Commands,
) {
    if pending.is_none() {
        return;
    }
    let Some(document) = document else {
        commands.remove_resource::<PendingCameraFit>();
        return;
    };
    let Ok(viewport) = viewports.single() else {
        return;
    };
    if viewport.0.size().min_element() <= 0.0 {
        return;
    }
    let (mut transform, mut projection, mut zoom) = camera.into_inner();
    fit_camera(&document, (&mut transform, &mut projection, &mut zoom), &window, viewport);
    commands.remove_resource::<PendingCameraFit>();
}

/// 取景到当前地图。
pub(crate) fn fit_camera(
    document: &StageDocument,
    camera: (&mut Transform, &mut Projection, &mut CameraZoom),
    window: &Window,
    viewport: (&ComputedNode, &UiGlobalTransform),
) {
    let Some(extent) = map_extent(&document.btl) else {
        return;
    };
    let map_size = extent.world;
    let (transform, projection, zoom) = camera;
    let Projection::Orthographic(orthographic) = projection else {
        return;
    };

    let scale_factor = window.scale_factor().max(1.0);
    let viewport_size = viewport.0.size() / scale_factor;
    let viewport_size = if viewport_size.min_element() > 0.0 {
        viewport_size
    } else {
        window.size()
    };
    if viewport_size.min_element() <= 0.0 {
        return;
    }
    let scale = (map_size.x / viewport_size.x)
        .max(map_size.y / viewport_size.y)
        .mul_add(CAMERA_FIT_MARGIN, 0.0)
        .clamp(MIN_ZOOM, MAX_ZOOM);

    let center = Vec2::new(map_size.x / 2.0, -map_size.y / 2.0);
    let viewport_center = viewport.1.affine().translation / scale_factor;
    let offset = viewport_center - window.size() * 0.5;

    orthographic.scale = scale;
    zoom.target = scale;
    transform.translation.x = center.x - offset.x * scale;
    transform.translation.y = center.y + offset.y * scale;
    transform.translation.z = 0.0;
}

/// 生成地形网格批次。
fn tile_batch(
    scene: &TileScene,
    atlas: &Atlas,
    materials: &TileMaterials,
    root: Entity,
    meshes: &mut Assets<Mesh>,
    tracked: &mut Vec<Handle<Mesh>>,
) -> TileBatch {
    let mut batch = Vec::new();

    for row in 0..scene.btl.master.map_height {
        for column in 0..scene.btl.master.map_width {
            tile_layers(
                scene,
                atlas,
                materials,
                IVec2::new(column, row),
                root,
                meshes,
                tracked,
                &mut batch,
            );
        }
    }

    batch
}

/// 生成指定地块在单个图集中的全部网格实体。
#[allow(clippy::too_many_arguments)]
fn tile_layers(
    scene: &TileScene,
    atlas: &Atlas,
    materials: &TileMaterials,
    grid: IVec2,
    root: Entity,
    meshes: &mut Assets<Mesh>,
    tracked: &mut Vec<Handle<Mesh>>,
    batch: &mut TileBatch,
) {
    let TileScene {
        btl,
        bin,
        owners,
    } = *scene;
    let master = &btl.master;
    let Some(x) = master.map_capture_x.checked_add(grid.x) else {
        return;
    };
    let Some(y) = master.map_capture_y.checked_add(grid.y) else {
        return;
    };
    let Some(index) = bin.index(x, y) else {
        return;
    };
    let Some(topography) = bin.topographies.get(index) else {
        return;
    };

    let position = grid_to_world(grid.x, grid.y);
    let row_bias = y as f32 * Z_ROW_BIAS;
    let column_bias = x as f32 * Z_COLUMN_BIAS;
    let material = materials.handle(owners.get(grid).filter(|_| !water_at(btl, bin, grid)));

    for (layer, (kind, id, offset)) in [
        (
            i32::from(topography.r#type),
            i32::from(topography.id),
            Vec2::new(f32::from(topography.x), f32::from(topography.y)),
        ),
        (
            i32::from(topography.decoration_a),
            i32::from(topography.decoration_a_id),
            Vec2::new(f32::from(topography.decoration_a_x), f32::from(topography.decoration_a_y)),
        ),
        (
            i32::from(topography.decoration_b),
            i32::from(topography.decoration_b_id),
            Vec2::new(f32::from(topography.decoration_b_x), f32::from(topography.decoration_b_y)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(frame) = atlas.terrain_frames.get(&(kind, id)) else {
            continue;
        };
        let frame_offset = frame.center_offset() + Vec2::new(offset.x, -offset.y);
        let mesh = meshes.add(quad_mesh(*frame, atlas.texture_size));
        tracked.push(mesh.clone());

        batch.push((
            TileObject {
                grid,
            },
            Mesh2d(mesh),
            MeshMaterial2d(material.clone()),
            MeshTag::new(index as u32),
            Transform::from_xyz(
                position.x + frame_offset.x,
                position.y + frame_offset.y,
                row_bias + column_bias + Z_TILE_LAYERS[layer],
            ),
            ChildOf(root),
        ));
    }
}

/// 创建带 UV 区域的四边形网格。
fn quad_mesh(frame: ImageFrame, texture_size: Vec2) -> Mesh {
    let half_width = frame.width / 2.0;
    let half_height = frame.height / 2.0;
    let [uv_min, uv_max] = frame.uv(texture_size);

    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [-half_width, half_height, 0.0],
                [half_width, half_height, 0.0],
                [half_width, -half_height, 0.0],
                [-half_width, -half_height, 0.0],
            ],
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![
                [uv_min.x, uv_min.y],
                [uv_max.x, uv_min.y],
                [uv_max.x, uv_max.y],
                [uv_min.x, uv_max.y],
            ],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]))
}

/// 构建按归属值索引的国家融合色表。
fn country_tints(btl: &Btl) -> Vec<Vec4> {
    btl.country_vec
        .iter()
        .map(|country| {
            let [red, green, blue] = country_rgb(country);
            let color = Color::srgb_u8(red, green, blue).to_linear();

            Vec4::new(color.red, color.green, color.blue, 1.0)
        })
        .collect()
}

/// 地图区域的网格维度与世界尺寸。
#[derive(Clone, Copy)]
struct MapExtent {
    /// 网格维度。
    grid: UVec2,
    /// 世界尺寸。
    world: Vec2,
}

/// 生成陆地底图。
fn spawn_land_base(
    commands: &mut Commands,
    btl: &Btl,
    land: &TextureImage,
    tile_mask: Handle<Image>,
    root: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<LandBaseMaterial>,
) -> Option<(Handle<Mesh>, Handle<LandBaseMaterial>)> {
    let extent = map_extent(btl)?;
    let size = extent.world;

    let material = materials.add(LandBaseMaterial {
        image: land.image.clone(),
        tile_mask,
        params: LandBaseParams {
            image_size: land.size,
            size,
            tile_width: GRID_WIDTH,
            tile_height: GRID_HEIGHT,
            grid_size: extent.grid,
        },
    });
    let mesh = meshes.add(Rectangle::from_size(size));

    commands.spawn((
        ChildOf(root),
        Mesh2d(mesh.clone()),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(size.x / 2.0, -size.y / 2.0, Z_LAND_BASE),
    ));

    Some((mesh, material))
}

/// 生成海洋底图。
fn spawn_sea_base(
    commands: &mut Commands,
    btl: &Btl,
    sea: &TextureImage,
    tile_mask: Handle<Image>,
    root: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<SeaMaterial>,
) -> Option<(Handle<Mesh>, Handle<SeaMaterial>)> {
    let extent = map_extent(btl)?;
    let size = extent.world;

    let material = materials.add(SeaMaterial {
        image: sea.image.clone(),
        tile_mask,
        params: LandSeaParams {
            tile_width: GRID_WIDTH,
            tile_height: GRID_HEIGHT,
            size,
            grid_size: extent.grid,
        },
    });
    let mesh = meshes.add(Rectangle::from_size(size));

    commands.spawn((
        ChildOf(root),
        Mesh2d(mesh.clone()),
        MeshMaterial2d(material.clone()),
        Transform::from_xyz(size.x / 2.0, -size.y / 2.0, Z_SEA_BASE),
    ));

    Some((mesh, material))
}

/// 计算地图区域的网格维度与世界尺寸。
fn map_extent(btl: &Btl) -> Option<MapExtent> {
    let columns = u32::try_from(btl.master.map_width).ok()?;
    let rows = u32::try_from(btl.master.map_height).ok()?;

    if columns == 0 || rows == 0 {
        return None;
    }

    Some(MapExtent {
        grid: UVec2::new(columns, rows),
        world: grid_world_size(columns as usize, rows as usize),
    })
}

/// 计算地块遮罩像素数据。
fn tile_mask_pixels(btl: &Btl, bin: &Bin, owners: &TileOwners) -> Option<Vec<u8>> {
    let master = &btl.master;
    let extent = map_extent(btl)?;
    let pixel_count =
        usize::try_from(extent.grid.x).ok()?.checked_mul(usize::try_from(extent.grid.y).ok()?)?;
    let mut pixels = Vec::with_capacity(pixel_count.checked_mul(4)?);

    for row in 0..master.map_height {
        for column in 0..master.map_width {
            let water = water_at(btl, bin, IVec2::new(column, row));
            let owner = (!water).then(|| owners.get(IVec2::new(column, row))).flatten();
            let color = country_color(btl, owner);

            pixels.extend_from_slice(&[
                color[0],
                color[1],
                color[2],
                if water {
                    0
                } else {
                    255
                },
            ]);
        }
    }

    Some(pixels)
}

/// 返回归属国家的地图配色，无归属时返回白色。
fn country_color(btl: &Btl, owner: Option<u8>) -> [u8; 3] {
    let Some(country) = owner.and_then(|owner| btl.country_vec.get(usize::from(owner))) else {
        return [u8::MAX; 3];
    };

    country_rgb(country)
}

/// 返回国家的 sRGB 地图配色。
fn country_rgb(country: &Country) -> [u8; 3] {
    [country.r8, country.g8, country.b8]
}

/// 生成地块遮罩纹理。
fn build_tile_mask(
    btl: &Btl,
    bin: &Bin,
    owners: &TileOwners,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let pixels = tile_mask_pixels(btl, bin, owners)?;
    let extent = map_extent(btl)?;
    let size = Extent3d {
        width: extent.grid.x,
        height: extent.grid.y,
        depth_or_array_layers: 1,
    };

    Some(images.add(Image::new(
        size,
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )))
}

/// 用地形与归属数据刷新已有的地块遮罩纹理。
fn update_tile_mask(
    btl: &Btl,
    bin: &Bin,
    owners: &TileOwners,
    mask: &Handle<Image>,
    images: &mut Assets<Image>,
) {
    let Some(pixels) = tile_mask_pixels(btl, bin, owners) else {
        return;
    };
    let Some(mut image) = images.get_mut(mask) else {
        return;
    };

    image.data = Some(pixels);
}

/// 城市渲染共用的图集帧、字体与地图数据。
struct CityScene<'a> {
    btl: &'a Btl,
    assets: &'a Wc4Assets,
    font: TextFont,
    width: usize,
}

impl<'a> CityScene<'a> {
    /// 构建城市渲染上下文。
    fn new(btl: &'a Btl, bin: &Bin, assets: &'a Wc4Assets, font: &EditorFont) -> Option<Self> {
        let width = usize::try_from(bin.info.width).ok().filter(|width| *width > 0)?;

        Some(Self {
            btl,
            assets,
            font: font.text_font(CITY_LABEL_FONT_SIZE),
            width,
        })
    }

    /// 返回城市所在的地块坐标。
    fn grid(&self, city: &City) -> Option<IVec2> {
        let index = usize::try_from(city.coordinate).ok()?;
        let map = index_to_grid(index, self.width);

        grid_position(&self.btl.master, map)
    }

    /// 返回城市外观对应的图片帧。
    fn frame(&self, city: &City) -> Option<&ImageFrame> {
        self.assets.city_frames.get(&city_asset_key(city))
    }

    /// 返回城市外观纹理。
    fn image(&self) -> Option<Handle<Image>> {
        Some(self.assets.buildings.as_ref()?.image.clone())
    }

    /// 返回城市名称文本。
    fn name(&self, city: &City) -> Option<&str> {
        self.assets.city_names.name(city.name)
    }

    /// 构建城市外观精灵。
    fn sprite(&self, frame: &ImageFrame, image: Handle<Image>) -> Sprite {
        Sprite {
            image,
            image_mode: SpriteImageMode::Tiled {
                tile_x: true,
                tile_y: true,
                stretch_value: 1.0,
            },
            custom_size: Some(Vec2::new(frame.width, frame.height)),
            rect: Some(frame.rect()),
            ..default()
        }
    }
}

/// 生成城市精灵与城市名称。
fn spawn_cities(
    commands: &mut Commands,
    document: &StageDocument,
    assets: &Wc4Assets,
    font: &EditorFont,
    root: Entity,
) {
    let Some(scene) = CityScene::new(&document.btl, &document.bin, assets, font) else {
        return;
    };

    for (index, city) in document.btl.city_vec.iter().enumerate() {
        let Some(grid) = scene.grid(city) else {
            continue;
        };

        spawn_city(commands, index, city, grid, &scene, root);
    }
}

/// 生成单个城市在指定地块上的精灵与名称。
fn spawn_city(
    commands: &mut Commands,
    index: usize,
    city: &City,
    grid: IVec2,
    scene: &CityScene,
    root: Entity,
) {
    let position = grid_to_world(grid.x, grid.y);

    if let Some(bundle) = city_sprite_bundle(index, city, grid, scene, root) {
        commands.spawn(bundle);
    }

    if let Some(name) = scene.name(city) {
        commands.spawn((
            CityObject {
                index,
                part: CityPart::Label,
            },
            CityName,
            ChildOf(root),
            Text2d::new(name),
            scene.font.clone(),
            TextLayout::justify(Justify::Center),
            Transform::from_xyz(position.x, position.y - CITY_LABEL_OFFSET, Z_CITY),
        ));
    }
}

/// 构建城市精灵实体所需的组件。
fn city_sprite_bundle(
    index: usize,
    city: &City,
    grid: IVec2,
    scene: &CityScene,
    root: Entity,
) -> Option<(CityObject, Sprite, Transform, ChildOf)> {
    let frame = scene.frame(city)?;
    let image = scene.image()?;
    let position = grid_to_world(grid.x, grid.y);
    let offset = frame.center_offset();

    Some((
        CityObject {
            index,
            part: CityPart::Sprite,
        },
        scene.sprite(frame, image),
        Transform::from_xyz(position.x + offset.x, position.y + offset.y, Z_CITY),
        ChildOf(root),
    ))
}

/// 军队令牌渲染共用的图集与地图数据。
struct ArmyScene<'a> {
    /// 场景数据。
    btl: &'a Btl,
    /// 旗帜令牌图集。
    tokens: FlagTokenAssets<'a>,
    /// 地图区域内的地块归属。
    owners: &'a TileOwners,
    /// 世界地图宽度。
    width: usize,
}

impl<'a> ArmyScene<'a> {
    /// 构建军队渲染上下文。
    fn new(btl: &'a Btl, bin: &Bin, assets: &'a Wc4Assets, owners: &'a TileOwners) -> Option<Self> {
        let width = usize::try_from(bin.info.width).ok().filter(|width| *width > 0)?;

        Some(Self {
            btl,
            tokens: FlagTokenAssets::new(assets),
            owners,
            width,
        })
    }

    /// 返回军队所在的地块坐标。
    fn grid(&self, army: &Army) -> Option<IVec2> {
        let index = usize::try_from(army.coordinate).ok()?;
        let map = index_to_grid(index, self.width);

        grid_position(&self.btl.master, map)
    }

    /// 返回地块归属的国家。
    fn owner(&self, grid: IVec2) -> Option<&'a Country> {
        let owner = self.owners.get(grid)?;

        self.btl.country_vec.get(usize::from(owner))
    }

    /// 构建指定地块上的军队旗帜令牌。
    fn bundles(&self, grid: IVec2, root: Entity) -> Vec<FlagTokenBundle> {
        flag_token_bundles(
            self.tokens,
            self.owner(grid),
            grid_to_world(grid.x, grid.y),
            army_token_z(self.btl, grid),
            root,
        )
    }
}

/// 生成地图上的全部军队令牌。
fn spawn_armies(
    commands: &mut Commands,
    document: &StageDocument,
    assets: &Wc4Assets,
    owners: &TileOwners,
    root: Entity,
) {
    let Some(scene) = ArmyScene::new(&document.btl, &document.bin, assets, owners) else {
        return;
    };

    for army in &document.btl.army_vec {
        let Some(grid) = scene.grid(army) else {
            continue;
        };

        spawn_army_tokens(commands, &scene, grid, root);
    }
}

/// 生成指定地块上的全部军队令牌。
fn spawn_army_tokens(commands: &mut Commands, scene: &ArmyScene, grid: IVec2, root: Entity) {
    for bundle in scene.bundles(grid, root) {
        commands.spawn(bundle).insert(ArmyObject {
            grid,
        });
    }
}

/// 返回军队令牌在指定地块上的深度。
fn army_token_z(btl: &Btl, grid: IVec2) -> f32 {
    let row = btl.master.map_capture_y.saturating_add(grid.y) as f32;
    let column = btl.master.map_capture_x.saturating_add(grid.x) as f32;

    Z_ARMY + row * Z_ROW_BIAS + column * Z_COLUMN_BIAS
}

/// 重建被编辑过的地块的渲染实体。
#[allow(clippy::too_many_arguments)]
pub(crate) fn refresh_tiles(
    mut dirty: ResMut<DirtyTiles>,
    mut render: Option<ResMut<Wc4Render>>,
    document: Option<Res<StageDocument>>,
    assets: Option<Res<Wc4Assets>>,
    font: Option<Res<EditorFont>>,
    mut assets_meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    objects: Query<(Entity, &TileObject, Option<&Mesh2d>)>,
    cities: Query<(Entity, &CityObject)>,
    armies: Query<(Entity, &ArmyObject)>,
    mut commands: Commands,
) {
    if dirty.is_empty() {
        return;
    }

    let Some(document) = document.as_deref() else {
        dirty.clear();
        return;
    };
    if dirty.epoch.is_some_and(|epoch| epoch != document.epoch) {
        dirty.clear();
        return;
    }

    // 场景资源未就绪时保留待刷项，等下一帧再应用。
    let (Some(render), Some(assets)) = (render.as_deref_mut(), assets.as_deref()) else {
        return;
    };
    let Some(batch) = dirty.take(document.epoch) else {
        return;
    };
    let DirtyBatch {
        tiles,
        city_sprites,
        city_labels,
        armies: army_grids,
        mask,
    } = batch;

    // 只刷新实际需要的图层；仅城市名称变化不重算归属与遮罩。
    let owners = (!tiles.is_empty() || !army_grids.is_empty() || mask)
        .then(|| TileOwners::resolve(&document.btl, &document.bin));

    for (entity, object, mesh) in &objects {
        if !tiles.contains(&object.grid) {
            continue;
        }

        if let Some(mesh) = mesh {
            assets_meshes.remove(mesh.id());
            render.meshes.retain(|handle| handle.id() != mesh.id());
        }
        commands.entity(entity).try_despawn();
    }

    for (entity, army) in &armies {
        if army_grids.contains(&army.grid) {
            commands.entity(entity).try_despawn();
        }
    }

    let root = render.root;
    if let Some(owners) = &owners {
        let scene = TileScene {
            btl: &document.btl,
            bin: &document.bin,
            owners,
        };
        let mut tile_batch = TileBatch::new();
        let mut tracked = Vec::new();

        for grid in &tiles {
            tile_layers(
                &scene,
                &assets.terrain,
                &render.terrain_materials,
                *grid,
                root,
                &mut assets_meshes,
                &mut tracked,
                &mut tile_batch,
            );
            if let (Some(plant), Some(materials)) = (&assets.plant, &render.plant_materials) {
                tile_layers(
                    &scene,
                    plant,
                    materials,
                    *grid,
                    root,
                    &mut assets_meshes,
                    &mut tracked,
                    &mut tile_batch,
                );
            }
        }
        render.meshes.append(&mut tracked);
        commands.spawn_batch(tile_batch);
    }

    if !city_sprites.is_empty() || !city_labels.is_empty() {
        let scene = font
            .as_deref()
            .and_then(|font| CityScene::new(&document.btl, &document.bin, assets, font));
        if let Some(scene) = &scene {
            let existing =
                cities.iter().map(|(entity, city)| ((city.index, city.part), entity)).collect();
            if !city_sprites.is_empty() {
                refresh_city_sprites(&mut commands, scene, &city_sprites, &existing, root);
            }
            if !city_labels.is_empty() {
                refresh_city_labels(&mut commands, scene, &city_labels, &existing, root);
            }
        } else {
            // 字体或城市资源未就绪时保留待刷项。
            dirty.city_sprites.extend(city_sprites);
            dirty.city_labels.extend(city_labels);
        }
    }

    if !army_grids.is_empty()
        && let Some(owners) = &owners
        && let Some(army_scene) = ArmyScene::new(&document.btl, &document.bin, assets, owners)
    {
        refresh_armies(&mut commands, &army_scene, &army_grids, root);
    }

    if mask
        && let Some(owners) = &owners
        && let Some(mask) = &render.tile_mask
    {
        update_tile_mask(&document.btl, &document.bin, owners, mask, &mut images);
    }
}

/// 更新指定地块上的城市精灵。
fn refresh_city_sprites(
    commands: &mut Commands,
    scene: &CityScene,
    grids: &HashSet<IVec2>,
    existing: &HashMap<(usize, CityPart), Entity>,
    root: Entity,
) {
    for (index, city) in scene.btl.city_vec.iter().enumerate() {
        let Some(grid) = scene.grid(city) else {
            continue;
        };
        if !grids.contains(&grid) {
            continue;
        }

        refresh_city_sprite(commands, index, city, grid, scene, existing, root);
    }
}

/// 更新单个城市的外观精灵，外观字段不影响名称实体。
fn refresh_city_sprite(
    commands: &mut Commands,
    index: usize,
    city: &City,
    grid: IVec2,
    scene: &CityScene,
    existing: &HashMap<(usize, CityPart), Entity>,
    root: Entity,
) {
    let sprite = existing.get(&(index, CityPart::Sprite)).copied();
    match (city_sprite_bundle(index, city, grid, scene, root), sprite) {
        (Some(bundle), Some(entity)) => {
            let (_, sprite, transform, _) = bundle;
            commands.entity(entity).try_insert((sprite, transform, Visibility::Visible));
        }
        (Some(bundle), None) => {
            commands.spawn(bundle);
        }
        (None, Some(entity)) => {
            commands.entity(entity).try_insert(Visibility::Hidden);
        }
        (None, None) => {}
    }
}

/// 更新指定地块上的城市名称。
fn refresh_city_labels(
    commands: &mut Commands,
    scene: &CityScene,
    grids: &HashSet<IVec2>,
    existing: &HashMap<(usize, CityPart), Entity>,
    root: Entity,
) {
    for (index, city) in scene.btl.city_vec.iter().enumerate() {
        let Some(grid) = scene.grid(city) else {
            continue;
        };
        if !grids.contains(&grid) {
            continue;
        }

        refresh_city_label(commands, index, city, grid, scene, existing, root);
    }
}

/// 更新单个城市的名称文本，名称字段不影响外观精灵。
fn refresh_city_label(
    commands: &mut Commands,
    index: usize,
    city: &City,
    grid: IVec2,
    scene: &CityScene,
    existing: &HashMap<(usize, CityPart), Entity>,
    root: Entity,
) {
    let label = existing.get(&(index, CityPart::Label)).copied();
    match (scene.name(city), label) {
        (Some(name), Some(entity)) => {
            commands.entity(entity).try_insert((Text2d::new(name), Visibility::Visible));
        }
        (Some(name), None) => {
            let position = grid_to_world(grid.x, grid.y);
            commands.spawn((
                CityObject {
                    index,
                    part: CityPart::Label,
                },
                CityName,
                ChildOf(root),
                Text2d::new(name),
                scene.font.clone(),
                TextLayout::justify(Justify::Center),
                Transform::from_xyz(position.x, position.y - CITY_LABEL_OFFSET, Z_CITY),
            ));
        }
        (None, Some(entity)) => {
            commands.entity(entity).try_insert(Visibility::Hidden);
        }
        (None, None) => {}
    }
}

/// 重建指定地块上的军队令牌。
fn refresh_armies(
    commands: &mut Commands,
    scene: &ArmyScene,
    grids: &HashSet<IVec2>,
    root: Entity,
) {
    for army in scene.btl.army_vec.iter() {
        let Some(grid) = scene.grid(army) else {
            continue;
        };
        if !grids.contains(&grid) {
            continue;
        }

        spawn_army_tokens(commands, scene, grid, root);
    }
}

/// 返回城市使用的图集键。
fn city_asset_key(city: &City) -> CityKey {
    let (kind, level) = if city.wonder == 0 {
        (CityKind::Building, city.level)
    } else {
        (CityKind::Capital, city.wonder)
    };

    let level = match level {
        16..=20 => 15,
        32..=34 => 31,
        _ => level,
    };

    CityKey {
        kind,
        level,
        appearance: city.appearance,
    }
}

/// 随相机缩放保持城市名称的可读尺寸；默认在任意缩放下显示。
pub(crate) fn update_city_label_scale(
    camera: Single<&Projection, With<MapCamera>>,
    settings: Option<Res<EditorSettings>>,
    mut labels: Query<&mut Transform, With<CityName>>,
) {
    let Projection::Orthographic(orthographic) = camera.into_inner() else {
        return;
    };
    let hide = settings.is_some_and(|settings| settings.hide_city_names_when_zoomed_out);
    let scale = city_label_scale(orthographic.scale, hide);

    for mut transform in &mut labels {
        transform.scale = Vec3::splat(scale);
    }
}

/// 返回城市名称的显示比例，比例为零时表示隐藏名称。
///
/// `hide_when_zoomed_out` 为真时，超过 [`CITY_LABEL_MAX_ZOOM`] 的远景缩放隐藏名称。
fn city_label_scale(orthographic_scale: f32, hide_when_zoomed_out: bool) -> f32 {
    if !orthographic_scale.is_finite() {
        return 0.0;
    }
    if hide_when_zoomed_out && orthographic_scale > CITY_LABEL_MAX_ZOOM {
        0.0
    } else {
        view_scale(orthographic_scale)
    }
}

/// 语言切换后刷新城市名称。
#[allow(clippy::too_many_arguments)]
pub(crate) fn refresh_city_names(
    revision: Res<CityNamesRevision>,
    document: Option<Res<StageDocument>>,
    assets: Option<Res<Wc4Assets>>,
    render: Option<Res<Wc4Render>>,
    font: Option<Res<EditorFont>>,
    labels: Query<(Entity, &CityObject)>,
    mut label_text: Query<(&mut Text2d, &mut Visibility)>,
    mut commands: Commands,
) {
    if !revision.is_changed() {
        return;
    }

    let (Some(document), Some(assets), Some(render), Some(font)) = (document, assets, render, font)
    else {
        return;
    };
    let Some(scene) = CityScene::new(&document.btl, &document.bin, &assets, &font) else {
        return;
    };

    let mut existing = HashMap::new();
    for (entity, object) in &labels {
        if object.part == CityPart::Label {
            existing.insert(object.index, entity);
        }
    }

    for (index, city) in document.btl.city_vec.iter().enumerate() {
        let name = scene.name(city);
        if let Some(entity) = existing.get(&index) {
            let Ok((mut text, mut visibility)) = label_text.get_mut(*entity) else {
                continue;
            };
            if let Some(name) = name {
                text.0 = name.to_owned();
                *visibility = Visibility::Visible;
            } else {
                *visibility = Visibility::Hidden;
            }
            continue;
        }

        let (Some(name), Some(grid)) = (name, scene.grid(city)) else {
            continue;
        };
        let position = grid_to_world(grid.x, grid.y);
        commands.spawn((
            CityObject {
                index,
                part: CityPart::Label,
            },
            CityName,
            ChildOf(render.root),
            Text2d::new(name),
            scene.font.clone(),
            TextLayout::justify(Justify::Center),
            Transform::from_xyz(position.x, position.y - CITY_LABEL_OFFSET, Z_CITY),
        ));
    }
}

/// 将地块指示图标移动到鼠标所在的地块。
pub(crate) fn update_tile_cursor(
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform), With<MapCamera>>,
    document: Option<Res<StageDocument>>,
    mut cursor: Single<(&mut Transform, &mut Visibility), With<TileCursor>>,
) {
    let Some(document) = document.as_deref() else {
        *cursor.1 = Visibility::Hidden;
        return;
    };

    let (camera, camera_transform) = camera.into_inner();
    let Some(grid) = cursor_to_grid(&window, camera, camera_transform)
        .filter(|grid| tile_summary(&document.btl, &document.bin, *grid).is_some())
    else {
        *cursor.1 = Visibility::Hidden;
        return;
    };
    let center = grid_to_world(grid.x, grid.y);
    let z = cursor.0.translation.z;

    cursor.0.translation = Vec3::new(center.x, center.y, z);
    *cursor.1 = Visibility::Visible;
}

/// 将选中标记移动到当前选中的地块。
pub(crate) fn update_selection_marker(
    selected: Res<SelectedTile>,
    document: Option<Res<StageDocument>>,
    mut marker: Query<(&mut Transform, &mut Visibility), With<SelectionMarker>>,
) {
    let Ok((mut transform, mut visibility)) = marker.single_mut() else {
        return;
    };

    let Some(grid) = selected.get().filter(|_| document.is_some()) else {
        *visibility = Visibility::Hidden;
        return;
    };

    let center = grid_to_world(grid.x, grid.y);
    transform.translation.x = center.x;
    transform.translation.y = center.y;
    *visibility = Visibility::Visible;
}

/// 地形图集材质。
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub(crate) struct InstanceMaterial {
    /// 图集纹理。
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    /// 地块融合色，与图集纹素相乘。
    #[uniform(2)]
    tint: Vec4,
}

impl Material2d for InstanceMaterial {
    fn fragment_shader() -> ShaderRef {
        INSTANCE_SHADER_PATH.into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// 地图叠加层的着色器参数。
#[derive(Clone, Copy, Debug, ShaderType)]
pub(crate) struct LandSeaParams {
    /// 单个网格的像素宽度。
    tile_width: f32,
    /// 单个网格的像素高度。
    tile_height: f32,
    /// 地图世界尺寸。
    size: Vec2,
    /// 地图网格尺寸。
    grid_size: UVec2,
}

/// 海洋底图材质。
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub(crate) struct SeaMaterial {
    /// 海洋纹理。
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    /// 地块遮罩。
    #[texture(2)]
    tile_mask: Handle<Image>,
    /// 着色器参数。
    #[uniform(3)]
    params: LandSeaParams,
}

impl Material2d for SeaMaterial {
    fn fragment_shader() -> ShaderRef {
        SEA_SHADER_PATH.into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// 陆地底图着色器参数。
#[derive(Clone, Copy, Debug, ShaderType)]
pub(crate) struct LandBaseParams {
    /// 地皮纹理尺寸。
    image_size: Vec2,
    /// 地图世界尺寸。
    size: Vec2,
    /// 单个网格的像素宽度。
    tile_width: f32,
    /// 单个网格的像素高度。
    tile_height: f32,
    /// 地图网格尺寸。
    grid_size: UVec2,
}

/// 陆地底图材质。
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub(crate) struct LandBaseMaterial {
    /// 地皮纹理。
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    /// 地块遮罩。
    #[texture(2)]
    tile_mask: Handle<Image>,
    /// 着色器参数。
    #[uniform(3)]
    params: LandBaseParams,
}

impl Material2d for LandBaseMaterial {
    fn fragment_shader() -> ShaderRef {
        LAND_BASE_SHADER_PATH.into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn city_asset_key_maps_out_of_range_levels() {
        let key = city_asset_key(&City {
            level: 18,
            ..default()
        });

        assert_eq!(key.kind, CityKind::Building);
        assert_eq!(key.level, 15);
    }

    #[test]
    fn city_label_scale_keeps_names_visible_by_default() {
        assert_eq!(city_label_scale(0.5, false), 1.0);
        assert_eq!(city_label_scale(1.0, false), 1.0);
        assert_eq!(city_label_scale(CITY_LABEL_MAX_ZOOM, false), CITY_LABEL_MAX_ZOOM);
        assert_eq!(city_label_scale(CITY_LABEL_MAX_ZOOM * 4.0, false), CITY_LABEL_MAX_ZOOM * 4.0);
    }

    #[test]
    fn city_label_scale_hides_names_when_requested() {
        assert_eq!(city_label_scale(CITY_LABEL_MAX_ZOOM, true), CITY_LABEL_MAX_ZOOM);
        assert_eq!(city_label_scale(CITY_LABEL_MAX_ZOOM + 0.01, true), 0.0);
        assert_eq!(city_label_scale(1.0, true), 1.0);
        assert_eq!(city_label_scale(f32::INFINITY, true), 0.0);
        assert_eq!(city_label_scale(f32::NAN, false), 0.0);
    }

    #[test]
    fn army_scene_maps_world_coordinates_to_grids() {
        let mut btl = test_btl();
        btl.master.map_width = 2;
        btl.master.map_height = 2;
        btl.army_vec = vec![
            Army {
                coordinate: 5,
                ..default()
            },
            Army {
                coordinate: -1,
                ..default()
            },
        ];
        let bin = Bin {
            info: crate::wc4::bin::BinInfo {
                width: 4,
                height: 4,
                ..default()
            },
            topographies: vec![crate::wc4::bin::Topography::default(); 16],
            trailing: Vec::new(),
        };
        let owners = TileOwners::resolve(&btl, &bin);
        let assets = test_assets();
        let scene = ArmyScene::new(&btl, &bin, &assets, &owners).unwrap();

        assert_eq!(scene.grid(&btl.army_vec[0]), Some(IVec2::new(1, 1)));
        assert_eq!(scene.grid(&btl.army_vec[1]), None);
    }

    fn test_btl() -> Btl {
        Btl {
            master: crate::wc4::btl_data::Master {
                map_width: 1,
                map_height: 1,
                total_tiles: 1,
                ..default()
            },
            country_vec: vec![Country {
                country: 5,
                ..default()
            }],
            province_vec: vec![0],
            belong_vec: vec![0],
            ..default()
        }
    }

    fn test_assets() -> Wc4Assets {
        Wc4Assets {
            terrain: Atlas {
                image: Handle::default(),
                terrain_frames: HashMap::new(),
                texture_size: Vec2::ONE,
            },
            plant: None,
            buildings: None,
            flags: None,
            battle: None,
            city_frames: HashMap::new(),
            city_names: crate::wc4::config::CityNames::default(),
            maps: crate::workspace::catalog::MapCatalog::default(),
            land: None,
            sea: None,
        }
    }

    #[test]
    fn dispose_releases_scene_assets() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<InstanceMaterial>>();
        world.init_resource::<Assets<LandBaseMaterial>>();
        world.init_resource::<Assets<SeaMaterial>>();

        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD));
        let mask = world.resource_mut::<Assets<Image>>().add(Image::default());
        let material = world.resource_mut::<Assets<InstanceMaterial>>().add(InstanceMaterial {
            image: mask.clone(),
            tint: Vec4::ONE,
        });
        let root = world.spawn_empty().id();
        world.insert_resource(Wc4Render {
            root,
            terrain_materials: TileMaterials {
                neutral: material.clone(),
                countries: Vec::new(),
            },
            plant_materials: None,
            tile_mask: Some(mask.clone()),
            meshes: vec![mesh.clone()],
            instance_materials: vec![material.clone()],
            land_materials: Vec::new(),
            sea_materials: Vec::new(),
        });

        dispose_render(&mut world);

        assert!(world.get_resource::<Wc4Render>().is_none());
        assert!(world.resource::<Assets<Mesh>>().get(&mesh).is_none());
        assert!(world.resource::<Assets<InstanceMaterial>>().get(&material).is_none());
        assert!(world.resource::<Assets<Image>>().get(&mask).is_none());
    }

    /// 单行三省，列 1 与列 2 继承列 0 的归属。
    fn ownership_scene() -> (Btl, Bin) {
        let btl = Btl {
            master: crate::wc4::btl_data::Master {
                map_width: 3,
                map_height: 1,
                total_tiles: 3,
                ..default()
            },
            country_vec: (0..3).map(|_| Country::default()).collect(),
            province_vec: vec![7, 7, 7],
            belong_vec: vec![1, u8::MAX, u8::MAX],
            ..default()
        };
        let bin = Bin {
            info: crate::wc4::bin::BinInfo {
                width: 3,
                height: 1,
                ..default()
            },
            topographies: vec![crate::wc4::bin::Topography::default(); 3],
            trailing: Vec::new(),
        };

        (btl, bin)
    }

    fn named_tile_field(label: &str) -> usize {
        field_index(tile_field_names(), label).unwrap()
    }

    fn named_city_field(label: &str) -> usize {
        field_index(attachments::field_names(AttachmentKind::City), label).unwrap()
    }

    fn tile_change(grid: IVec2, field: usize, before: i32, after: i32) -> Change {
        Change {
            epoch: 1,
            target: Target::Tile {
                grid,
                field,
            },
            before,
            after,
        }
    }

    #[test]
    fn terrain_offset_only_marks_the_edited_tile() {
        let (mut btl, mut bin) = ownership_scene();
        let grid = IVec2::new(1, 0);
        let field = named_tile_field("Offset X");
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 5));

        let mut dirty = DirtyTiles::default();
        mark_change(&mut dirty, tile_change(grid, field, 0, 5), &btl, &bin);

        assert_eq!(dirty.tiles, HashSet::from([grid]));
        assert!(dirty.armies.is_empty());
        assert!(dirty.city_sprites.is_empty());
        assert!(!dirty.mask);
        assert!(!dirty.province_boundaries);
        assert!(!dirty.country_boundaries);
    }

    #[test]
    fn only_a_water_flip_marks_the_mask_and_country_boundaries() {
        let (mut btl, mut bin) = ownership_scene();
        let grid = IVec2::new(1, 0);
        let field = named_tile_field("Terrain");

        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 1));
        let mut water = DirtyTiles::default();
        mark_change(&mut water, tile_change(grid, field, 0, 1), &btl, &bin);
        assert_eq!(water.tiles, HashSet::from([grid]));
        assert!(water.mask);
        assert!(water.country_boundaries);
        assert!(!water.province_boundaries);

        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 2));
        let mut back = DirtyTiles::default();
        mark_change(&mut back, tile_change(grid, field, 1, 2), &btl, &bin);
        assert_eq!(back.tiles, HashSet::from([grid]));
        assert!(back.mask);
        assert!(back.country_boundaries);

        let mut land = DirtyTiles::default();
        mark_change(&mut land, tile_change(grid, field, 0, 2), &btl, &bin);
        assert_eq!(land.tiles, HashSet::from([grid]));
        assert!(!land.mask);
        assert!(!land.country_boundaries);
    }

    #[test]
    fn belong_change_covers_remote_inheritors() {
        let (mut btl, mut bin) = ownership_scene();
        let field = named_tile_field("Belong");
        let grid = IVec2::new(0, 0);
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 2));

        let mut dirty = DirtyTiles::default();
        mark_change(&mut dirty, tile_change(grid, field, 1, 2), &btl, &bin);

        let all = HashSet::from([IVec2::new(0, 0), IVec2::new(1, 0), IVec2::new(2, 0)]);
        assert_eq!(dirty.tiles, all);
        assert_eq!(dirty.armies, all);
        assert!(dirty.mask);
        assert!(dirty.country_boundaries);
        assert!(!dirty.province_boundaries);
    }

    #[test]
    fn belong_change_on_a_non_representative_tile_is_local() {
        let (mut btl, mut bin) = ownership_scene();
        let field = named_tile_field("Belong");
        let grid = IVec2::new(1, 0);
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 2));

        let mut dirty = DirtyTiles::default();
        mark_change(&mut dirty, tile_change(grid, field, i32::from(u8::MAX), 2), &btl, &bin);

        assert_eq!(dirty.tiles, HashSet::from([grid]));
        assert_eq!(dirty.armies, HashSet::from([grid]));
        assert!(dirty.mask);
        assert!(dirty.country_boundaries);
    }

    #[test]
    fn province_change_marks_the_boundary_and_actual_owner_difference() {
        let (mut btl, mut bin) = ownership_scene();
        let field = named_tile_field("Province");
        let grid = IVec2::new(1, 0);
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 8));

        let mut dirty = DirtyTiles::default();
        mark_change(&mut dirty, tile_change(grid, field, 7, 8), &btl, &bin);

        assert_eq!(dirty.tiles, HashSet::from([grid]));
        assert_eq!(dirty.armies, HashSet::from([grid]));
        assert!(dirty.province_boundaries);
        assert!(dirty.mask);
        assert!(dirty.country_boundaries);
    }

    #[test]
    fn province_change_without_owner_change_only_marks_the_province_boundary() {
        let (mut btl, mut bin) = ownership_scene();
        btl.belong_vec = vec![1; 3];
        let field = named_tile_field("Province");
        let grid = IVec2::new(1, 0);
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 8));

        let mut dirty = DirtyTiles::default();
        mark_change(&mut dirty, tile_change(grid, field, 7, 8), &btl, &bin);

        assert!(dirty.tiles.is_empty());
        assert!(dirty.armies.is_empty());
        assert!(dirty.province_boundaries);
        assert!(!dirty.mask);
        assert!(!dirty.country_boundaries);
    }

    #[test]
    fn city_fields_refresh_only_their_visual_layer() {
        let (mut btl, bin) = ownership_scene();
        btl.city_vec = vec![City {
            coordinate: 0,
            ..default()
        }];
        let grid = IVec2::new(0, 0);
        let attachment = Attachment {
            kind: AttachmentKind::City,
            index: 0,
        };

        let name = named_city_field("Name");
        assert!(attachments::set_field_value(&mut btl, attachment, name, 1));
        let mut labels = DirtyTiles::default();
        mark_change(
            &mut labels,
            Change {
                epoch: 1,
                target: Target::Attachment {
                    grid,
                    attachment,
                    field: name,
                },
                before: 0,
                after: 1,
            },
            &btl,
            &bin,
        );
        assert_eq!(labels.city_labels, HashSet::from([grid]));
        assert!(labels.city_sprites.is_empty());
        assert!(labels.tiles.is_empty());
        assert!(!labels.mask);

        let level = named_city_field("Level");
        assert!(attachments::set_field_value(&mut btl, attachment, level, 2));
        let mut sprites = DirtyTiles::default();
        mark_change(
            &mut sprites,
            Change {
                epoch: 1,
                target: Target::Attachment {
                    grid,
                    attachment,
                    field: level,
                },
                before: 0,
                after: 2,
            },
            &btl,
            &bin,
        );
        assert_eq!(sprites.city_sprites, HashSet::from([grid]));
        assert!(sprites.city_labels.is_empty());
        assert!(sprites.tiles.is_empty());
    }

    #[test]
    fn fields_without_visual_dependencies_produce_no_refresh() {
        let (mut btl, bin) = ownership_scene();
        btl.city_vec = vec![City {
            coordinate: 0,
            ..default()
        }];
        let grid = IVec2::new(0, 0);
        let attachment = Attachment {
            kind: AttachmentKind::City,
            index: 0,
        };
        let hatred = named_city_field("Hatred");
        assert!(attachments::set_field_value(&mut btl, attachment, hatred, 5));

        let mut dirty = DirtyTiles::default();
        mark_change(
            &mut dirty,
            Change {
                epoch: 1,
                target: Target::Attachment {
                    grid,
                    attachment,
                    field: hatred,
                },
                before: 0,
                after: 5,
            },
            &btl,
            &bin,
        );

        assert!(dirty.is_empty());
    }

    #[test]
    fn boundary_flags_merge_within_a_generation_and_drop_stale_ones() {
        let mut dirty = DirtyTiles::default();
        assert!(dirty.accept(1));
        dirty.mark_province_boundaries();
        dirty.mark_province_boundaries();
        dirty.mark_tile(IVec2::X);

        assert!(dirty.take_province_boundaries(1));
        assert!(!dirty.take_province_boundaries(1));
        assert!(!dirty.take_province_boundaries(2));
        assert!(dirty.is_empty());
    }

    #[test]
    fn mark_change_ignores_requests_whose_value_is_not_stored() {
        let (btl, bin) = ownership_scene();
        let grid = IVec2::new(1, 0);
        let field = named_tile_field("Offset X");
        let mut dirty = DirtyTiles::default();

        mark_change(&mut dirty, tile_change(grid, field, 0, 5), &btl, &bin);

        assert!(dirty.is_empty());
    }

    #[test]
    fn stale_epoch_changes_are_rejected_even_when_the_value_matches() {
        let (mut btl, mut bin) = ownership_scene();
        let grid = IVec2::new(1, 0);
        let field = named_tile_field("Offset X");
        assert!(crate::wc4::tile::set_tile_field(&mut btl, &mut bin, grid, field, 5));

        let mut dirty = DirtyTiles::default();
        assert!(dirty.accept(2));
        mark_change(&mut dirty, tile_change(grid, field, 0, 5), &btl, &bin);

        assert!(dirty.is_empty());
    }
}
