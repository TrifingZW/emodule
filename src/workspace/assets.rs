//! Workspace 游戏资源的准备与图片解码。

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use bevy::{
    asset::RenderAssetUsages,
    image::{
        CompressedImageFormats, ImageAddressMode, ImageSampler, ImageSamplerDescriptor, ImageType,
    },
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{
    catalog::{MapCatalog, WorkspaceCatalog},
    error::WorkspaceError,
    layout::{Workspace, WorkspaceKind},
    rel_path::RelPath,
    settings::{AtlasQuality, EditorSettings},
    text,
};
use crate::wc4::{
    config::{CityNames, ImageXml, TerrainXml},
    pkm,
    resource::{CityKey, CityKind, ImageFrame},
};

/// 已解码图片。
pub(crate) struct PreparedImage {
    /// Bevy 图片。
    pub(crate) image: Image,
    /// 像素尺寸。
    pub(crate) size: Vec2,
    /// 来源路径。
    pub(crate) source: RelPath,
}

/// 已准备的图集。
pub(crate) struct PreparedAtlas {
    /// 图集图片。
    pub(crate) image: PreparedImage,
    /// 图片名称到帧的查找表。
    pub(crate) frames: HashMap<String, ImageFrame>,
    /// 地形键到帧的查找表。
    pub(crate) terrain_frames: HashMap<(i32, i32), ImageFrame>,
}

/// 已准备的独立纹理。
pub(crate) struct PreparedTexture {
    /// 图片。
    pub(crate) image: PreparedImage,
}

/// Workspace 准备结果。
pub(crate) struct PreparedWorkspace {
    /// 已打开的工作区。
    pub(crate) workspace: Workspace,
    /// 场景与语言目录。
    pub(crate) catalog: WorkspaceCatalog,
    /// 地图表。
    pub(crate) maps: MapCatalog,
    /// 城市名称。
    pub(crate) city_names: CityNames,
    /// 地形图集。
    pub(crate) terrain: PreparedAtlas,
    /// 植被图集。
    pub(crate) plant: Option<PreparedAtlas>,
    /// 建筑图集。
    pub(crate) buildings: Option<PreparedAtlas>,
    /// 军队旗帜图集。
    pub(crate) flags: Option<PreparedAtlas>,
    /// 战斗界面图集。
    pub(crate) battle: Option<PreparedAtlas>,
    /// 城市外观帧。
    pub(crate) city_frames: HashMap<CityKey, ImageFrame>,
    /// MOD 陆地底图。
    pub(crate) land: Option<PreparedTexture>,
    /// MOD 海洋底图。
    pub(crate) sea: Option<PreparedTexture>,
    /// 警告。
    pub(crate) warnings: Vec<String>,
    /// 信息摘要。
    pub(crate) summary: Vec<String>,
    /// 解析后的语言。
    pub(crate) language: String,
}

/// 准备 Workspace。
pub(crate) fn prepare_workspace(
    selected: &Path,
    settings: &EditorSettings,
) -> Result<PreparedWorkspace, WorkspaceError> {
    let workspace = Workspace::open(selected)?;
    info!("Workspace 身份 {}: {}", workspace.id, workspace.assets_root.display());
    let mut catalog = super::catalog::scan(&workspace)?;
    let (maps, mut warnings) = super::catalog::load_maps(&workspace);
    warnings.append(&mut catalog.warnings);
    for map in maps.files() {
        if !workspace.exists(&map.file) {
            warnings.push(format!("地图 {} 的文件不存在: {}", map.id, map.file));
        }
    }

    let terrain_path = RelPath::parse("config/def_mapterrain.xml")
        .map_err(|error| WorkspaceError::new(error.to_string()))?;
    let terrain_path = workspace.find(&terrain_path).unwrap_or(terrain_path);
    let (terrain_xml, terrain_warnings) =
        text::read_xml::<TerrainXml>(&workspace, &terrain_path)
            .map_err(|error| WorkspaceError::at(error.path, error.message))?;
    warnings.extend(terrain_warnings);

    let LoadedCityNames {
        language,
        names: city_names,
        ..
    } = load_city_names(&workspace, &catalog.languages, &settings.language, &mut warnings);

    let map_list = maps
        .files()
        .map(|map| format!("{}:{} ({}×{}px)", map.id, map.name, map.pixel_width, map.pixel_height))
        .collect::<Vec<_>>()
        .join(", ");
    let kind = match workspace.kind {
        WorkspaceKind::ApkRoot => "APK 根目录",
        WorkspaceKind::AssetsRoot => "assets 目录",
    };
    let mut summary = vec![
        format!("Workspace: {} ({kind})", workspace.name),
        format!("资源根: {}", workspace.assets_root.display()),
        format!(
            "场景: {} 个（{} 个旧格式暂不支持）",
            catalog.stages.len(),
            catalog.stages.iter().filter(|entry| !entry.supported).count()
        ),
        format!(
            "地图: {} 张 [{map_list}] ({})",
            maps.maps.len(),
            if maps.fallback {
                "world.bin 回退"
            } else {
                "def_map.xml"
            }
        ),
        format!(
            "语言: {}",
            if catalog.languages.is_empty() {
                "无".to_owned()
            } else {
                catalog.languages.join(", ")
            }
        ),
        format!("城市名: {} 条", city_names.len()),
    ];

    let terrain = load_required_atlas(
        &workspace,
        &terrain_xml,
        &["terrain_hd", "terrain"],
        settings.atlas_quality,
        &mut warnings,
    )?;
    let plant = load_optional_atlas(
        &workspace,
        &terrain_xml,
        &["plant_hd", "plant"],
        settings.atlas_quality,
        &mut warnings,
    );
    let buildings = load_optional_atlas(
        &workspace,
        &terrain_xml,
        &["buildings_hd", "buildings"],
        settings.atlas_quality,
        &mut warnings,
    );
    let flags = load_optional_atlas(
        &workspace,
        &terrain_xml,
        &["image/image_flags_hd", "image_flags_hd", "image/image_flags", "image_flags"],
        settings.atlas_quality,
        &mut warnings,
    );
    let battle = load_optional_atlas(
        &workspace,
        &terrain_xml,
        &["battleres_hd", "image/battleres_hd", "battleres", "image/battleres"],
        settings.atlas_quality,
        &mut warnings,
    );

    match (&flags, &battle) {
        (None, None) => {
            warnings.push("未找到军队旗帜与战斗图集，军队将不会显示".to_owned());
        }
        (None, Some(_)) => {
            warnings.push("未找到军队旗帜图集，军队将仅显示国家色圆环".to_owned());
        }
        _ => {}
    }

    let city_frames =
        buildings.as_ref().map(|atlas| city_frames_from_atlas(&atlas.frames)).unwrap_or_default();

    let (land, sea) = load_base_overrides(&workspace, &mut warnings);

    // 检查地形配置引用的图片是否存在于任一层图集。
    let mut available = HashSet::new();
    for atlas in std::iter::once(&terrain).chain(plant.as_ref()).chain(buildings.as_ref()) {
        available.extend(atlas.frames.keys().cloned());
    }
    let missing = terrain_xml
        .terrains()
        .iter()
        .flat_map(|terrain| terrain.tiles.iter())
        .filter_map(|tile| tile.image.as_ref())
        .filter(|name| !available.contains(*name))
        .collect::<HashSet<_>>();
    if !missing.is_empty() {
        let sample =
            missing.iter().take(8).map(|name| name.as_str()).collect::<Vec<_>>().join(", ");
        warnings.push(format!(
            "地形配置引用了 {} 个图集中不存在的图片（示例: {sample}）",
            missing.len()
        ));
    }

    summary.push(format!("地形图集: {}", terrain.image.source));
    if let Some(plant) = &plant {
        summary.push(format!("植被图集: {}", plant.image.source));
    }
    if let Some(buildings) = &buildings {
        summary.push(format!("建筑图集: {}", buildings.image.source));
    }
    if let Some(flags) = &flags {
        summary.push(format!("旗帜图集: {}", flags.image.source));
    }
    if let Some(battle) = &battle {
        summary.push(format!("战斗图集: {}", battle.image.source));
    }

    Ok(PreparedWorkspace {
        workspace,
        catalog,
        maps,
        city_names,
        terrain,
        plant,
        buildings,
        flags,
        battle,
        city_frames,
        land,
        sea,
        warnings,
        summary,
        language,
    })
}

/// 已选定的城市名称表。
pub(crate) struct LoadedCityNames {
    /// 实际使用的语言代码。
    pub(crate) language: String,
    /// 城市名称；读取失败时为空表。
    pub(crate) names: CityNames,
    /// 是否成功读取并解析名称表。
    pub(crate) loaded: bool,
}

/// 加载城市名称表。
pub(crate) fn load_city_names(
    workspace: &Workspace,
    languages: &[String],
    requested: &str,
    warnings: &mut Vec<String>,
) -> LoadedCityNames {
    let mut selected = requested.to_owned();
    if !languages.iter().any(|language| language == &selected) {
        selected = if languages.iter().any(|language| language == "cn") {
            "cn".to_owned()
        } else if languages.iter().any(|language| language == "en") {
            "en".to_owned()
        } else {
            languages.first().cloned().unwrap_or_else(|| requested.to_owned())
        };
        if selected != requested {
            warnings.push(format!("语言 {requested} 不可用，已使用 {selected}"));
        }
    }

    let Ok(path) = RelPath::parse(&format!("stringtable_{selected}.ini")) else {
        return LoadedCityNames {
            language: selected,
            names: CityNames::default(),
            loaded: false,
        };
    };
    let path = workspace.find(&path).unwrap_or(path);

    match workspace.read(&path) {
        Ok(bytes) => {
            match crate::wc4::config::parse_city_names(&bytes, &workspace.resolve(&path)) {
                Ok((names, mut city_warnings)) => {
                    warnings.append(&mut city_warnings);
                    LoadedCityNames {
                        language: selected,
                        names,
                        loaded: true,
                    }
                }
                Err(error) => {
                    warnings.push(format!("城市名称表解析失败: {error}"));
                    LoadedCityNames {
                        language: selected,
                        names: CityNames::default(),
                        loaded: false,
                    }
                }
            }
        }
        Err(error) => {
            warnings.push(format!("城市名称表不可用: {error}"));
            LoadedCityNames {
                language: selected,
                names: CityNames::default(),
                loaded: false,
            }
        }
    }
}

/// 加载必需图集。
fn load_required_atlas(
    workspace: &Workspace,
    terrain_xml: &TerrainXml,
    stems: &[&str],
    quality: AtlasQuality,
    warnings: &mut Vec<String>,
) -> Result<PreparedAtlas, WorkspaceError> {
    load_atlas(workspace, terrain_xml, stems, quality, warnings)?
        .ok_or_else(|| WorkspaceError::at(&workspace.assets_root, "未找到可用的地形图集"))
}

/// 加载可选图集。
fn load_optional_atlas(
    workspace: &Workspace,
    terrain_xml: &TerrainXml,
    stems: &[&str],
    quality: AtlasQuality,
    warnings: &mut Vec<String>,
) -> Option<PreparedAtlas> {
    match load_atlas(workspace, terrain_xml, stems, quality, warnings) {
        Ok(atlas) => atlas,
        Err(error) => {
            warnings.push(error.to_string());
            None
        }
    }
}

/// 按画质偏好加载图集。
fn load_atlas(
    workspace: &Workspace,
    terrain_xml: &TerrainXml,
    stems: &[&str],
    quality: AtlasQuality,
    warnings: &mut Vec<String>,
) -> Result<Option<PreparedAtlas>, WorkspaceError> {
    let mut order = stems.to_vec();

    match quality {
        AtlasQuality::Hd if stems.len() > 1 => {}
        AtlasQuality::Sd if stems.len() > 1 => {
            order.reverse();
        }
        _ => {}
    }

    for stem in order {
        let xml_path = RelPath::parse(&format!("{stem}.xml"))
            .map_err(|error| WorkspaceError::new(error.to_string()))?;

        let Some(xml_path) = workspace.find(&xml_path) else {
            continue;
        };

        let (image_xml, xml_warnings) = match text::read_xml::<ImageXml>(workspace, &xml_path) {
            Ok(value) => value,
            Err(error) => {
                warnings.push(error.to_string());
                continue;
            }
        };
        warnings.extend(xml_warnings);

        let texture_name = image_xml
            .texture
            .as_ref()
            .map(|texture| texture.name.trim())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{stem}.png"));
        let texture_path =
            match resolve_texture(workspace, xml_path.parent().as_ref(), &texture_name) {
                Ok(path) => path,
                Err(error) => {
                    warnings.push(error.to_string());
                    continue;
                }
            };
        let Some(texture_path) = texture_path else {
            warnings.push(format!("图集 {xml_path} 声明的纹理 {texture_name} 未找到"));
            continue;
        };

        let bytes = match workspace.read(&texture_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                warnings.push(error.to_string());
                continue;
            }
        };
        let image = match decode_image(
            &bytes,
            &texture_path,
            ImageSampler::Descriptor(ImageSamplerDescriptor::linear()),
        ) {
            Ok(image) => image,
            Err(error) => {
                warnings.push(error.to_string());
                continue;
            }
        };
        let frames = build_frames(&image_xml, image.size, &texture_path, warnings);
        if frames.is_empty() {
            warnings.push(format!("图集 {xml_path} 未包含可用帧"));
            continue;
        }
        let terrain_frames = build_terrain_frames(terrain_xml, &frames);

        return Ok(Some(PreparedAtlas {
            image,
            frames,
            terrain_frames,
        }));
    }

    Ok(None)
}

/// 解析图集声明的纹理文件。
///
/// 纹理名称优先相对 XML 所在目录解析，其次回退到资源根，以兼容
/// 将图集 XML 与纹理放在 `image/` 等子目录的 MOD。
fn resolve_texture(
    workspace: &Workspace,
    base: Option<&RelPath>,
    name: &str,
) -> Result<Option<RelPath>, WorkspaceError> {
    let name = name.replace('\\', "/");
    let mut bases = Vec::new();

    if let Some(base) = base
        && let Ok(path) = RelPath::parse(&format!("{}/{name}", base.display()))
    {
        bases.push(path);
    }
    bases.push(RelPath::parse(&name).map_err(|error| WorkspaceError::new(error.to_string()))?);

    for path in bases {
        for candidate in texture_candidates(path) {
            if let Some(found) = workspace.find(&candidate) {
                return Ok(Some(found));
            }
        }
    }

    Ok(None)
}

/// 返回纹理路径在常见扩展名之间的候选列表。
fn texture_candidates(path: RelPath) -> Vec<RelPath> {
    let mut candidates = vec![path.clone()];

    match path.extension().as_deref() {
        Some("png") => {
            candidates.push(path.with_extension("webp"));
            candidates.push(path.with_extension("pkm"));
        }
        Some("webp") => {
            candidates.push(path.with_extension("png"));
            candidates.push(path.with_extension("pkm"));
        }
        Some("pkm") => {
            candidates.push(path.with_extension("webp"));
            candidates.push(path.with_extension("png"));
        }
        _ => {
            let parent = path.parent();
            let file_name = path.file_name().unwrap_or_default();
            let stem = file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem);
            for extension in ["webp", "png", "pkm"] {
                let candidate = parent.as_ref().map_or_else(
                    || format!("{stem}.{extension}"),
                    |parent| format!("{}/{stem}.{extension}", parent.display()),
                );
                if let Ok(candidate) = RelPath::parse(&candidate) {
                    candidates.push(candidate);
                }
            }
        }
    }

    candidates
}

/// 构建图片名称到帧的查找表。
fn build_frames(
    xml: &ImageXml,
    texture_size: Vec2,
    source: &RelPath,
    warnings: &mut Vec<String>,
) -> HashMap<String, ImageFrame> {
    let mut frames = HashMap::new();
    let mut invalid = 0usize;

    for info in xml.infos() {
        let frame = ImageFrame::from_info(info);

        if !frame.is_valid(texture_size) {
            invalid += 1;
            continue;
        }

        frames.insert(info.name.clone(), frame);
    }

    if invalid > 0 {
        warnings.push(format!("{source}: 跳过 {invalid} 个越界图集帧"));
    }

    frames
}

/// 构建地形键到帧的查找表。
fn build_terrain_frames(
    xml: &TerrainXml,
    frames: &HashMap<String, ImageFrame>,
) -> HashMap<(i32, i32), ImageFrame> {
    xml.terrains()
        .iter()
        .flat_map(|terrain| {
            terrain.tiles.iter().filter_map(|tile| {
                let name = tile.image.as_ref()?;
                let frame = frames.get(name)?;

                Some(((terrain.terrain, tile.idx), *frame))
            })
        })
        .collect()
}

/// 从已选建筑图集构建城市外观帧。
fn city_frames_from_atlas(frames: &HashMap<String, ImageFrame>) -> HashMap<CityKey, ImageFrame> {
    frames
        .iter()
        .filter_map(|(name, frame)| {
            let key = city_frame_key(name)?;

            Some((key, *frame))
        })
        .collect()
}

/// 加载 MOD 提供的底图覆盖。
fn load_base_overrides(
    workspace: &Workspace,
    warnings: &mut Vec<String>,
) -> (Option<PreparedTexture>, Option<PreparedTexture>) {
    let land = load_override(workspace, "land", true, warnings);
    let sea = load_override(workspace, "sea", false, warnings);

    (land, sea)
}

/// 加载单个底图覆盖。
fn load_override(
    workspace: &Workspace,
    kind: &str,
    repeat: bool,
    warnings: &mut Vec<String>,
) -> Option<PreparedTexture> {
    let stems = [format!("map_{kind}"), format!("map_{kind}@2x")];
    let mut candidates = Vec::new();

    for stem in &stems {
        for extension in ["png", "webp", "pkm"] {
            if let Ok(path) = RelPath::parse(&format!("{stem}.{extension}")) {
                candidates.push(path);
            }
        }
    }

    for candidate in candidates {
        let Some(path) = workspace.find(&candidate) else {
            continue;
        };
        let sampler = if repeat {
            ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..ImageSamplerDescriptor::linear()
            })
        } else {
            ImageSampler::Descriptor(ImageSamplerDescriptor::linear())
        };

        let bytes = match workspace.read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                warnings.push(error.to_string());
                continue;
            }
        };

        match decode_image(&bytes, &path, sampler) {
            Ok(image) => {
                info!("使用 MOD 底图 {}", image.source);
                return Some(PreparedTexture {
                    image,
                });
            }
            Err(error) => warnings.push(error.to_string()),
        }
    }

    if let Ok(path) = RelPath::parse(&format!("map_{kind}@2x.pkm"))
        && workspace.find(&path).is_some()
    {
        warnings.push(format!("检测到 PKM 底图 map_{kind}@2x.pkm，但解码不可用"));
    }

    None
}

/// 解码图片文件。
pub(crate) fn decode_image(
    bytes: &[u8],
    path: &RelPath,
    sampler: ImageSampler,
) -> Result<PreparedImage, WorkspaceError> {
    let extension = path.extension().unwrap_or_default();

    let image = if extension == "pkm" {
        let decoded =
            pkm::decode(bytes).map_err(|error| WorkspaceError::at(path.as_path(), error))?;
        let mut image = Image::new(
            Extent3d {
                width: decoded.width,
                height: decoded.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            decoded.rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = sampler;
        image
    } else {
        Image::from_buffer(
            bytes,
            ImageType::Extension(&extension),
            CompressedImageFormats::NONE,
            true,
            sampler,
            RenderAssetUsages::default(),
        )
        .map_err(|error| WorkspaceError::at(path.as_path(), error.to_string()))?
    };

    const MAX_PIXELS: u64 = 8192 * 8192;
    let pixels = u64::from(image.width()) * u64::from(image.height());
    if pixels > MAX_PIXELS {
        return Err(WorkspaceError::at(path.as_path(), "图片像素数超过安全上限"));
    }
    let size = Vec2::new(image.width() as f32, image.height() as f32);
    if size.min_element() <= 0.0 {
        return Err(WorkspaceError::at(path.as_path(), "图片尺寸为零"));
    }

    Ok(PreparedImage {
        image,
        size,
        source: path.clone(),
    })
}

/// 解析城市图片名称，返回分类、等级与外观编号。
pub(crate) fn city_frame_key(name: &str) -> Option<CityKey> {
    let (base, extension) = name.rsplit_once('.')?;
    if !extension.eq_ignore_ascii_case("png") {
        return None;
    }
    let mut parts = base.split('_');

    let prefix = parts.next().filter(|part| !part.is_empty())?;
    let kind = match prefix {
        "building" => CityKind::Building,
        "capital" => CityKind::Capital,
        _ => return None,
    };
    let level = parse_number(parts.next())?;
    let appearance = match parts.next() {
        Some(part) => parse_number(Some(part))?,
        None => 1,
    };

    if parts.next().is_some() {
        return None;
    }

    Some(CityKey {
        kind,
        level,
        appearance,
    })
}

/// 解析 `u8` 范围内的十进制数字。
fn parse_number(part: Option<&str>) -> Option<u8> {
    let part = part?;

    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    fn open(name: &str, files: &[(&str, &str)]) -> (PathBuf, Workspace) {
        let root =
            std::env::temp_dir().join(format!("emodule-city-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets/stage")).unwrap();
        fs::create_dir_all(root.join("assets/config")).unwrap();
        fs::write(root.join("assets/world.bin"), []).unwrap();
        for (path, content) in files {
            fs::write(root.join("assets").join(path), content).unwrap();
        }

        let workspace = Workspace::open(&root).unwrap();

        (root, workspace)
    }

    #[test]
    fn loads_requested_language_and_falls_back() {
        let (root, workspace) = open(
            "load",
            &[
                ("stringtable_cn.ini", "battle_cityname_001=北京\n"),
                ("stringtable_en.ini", "battle_cityname_001=London\n"),
            ],
        );
        let languages = ["cn".to_owned(), "en".to_owned()];
        let mut warnings = Vec::new();

        let loaded = load_city_names(&workspace, &languages, "en", &mut warnings);
        assert!(loaded.loaded);
        assert_eq!(loaded.language, "en");
        assert_eq!(loaded.names.name(1), Some("London"));
        assert!(warnings.is_empty());

        let fallback = load_city_names(&workspace, &languages, "de", &mut warnings);
        assert!(fallback.loaded);
        assert_eq!(fallback.language, "cn");
        assert_eq!(fallback.names.name(1), Some("北京"));
        assert_eq!(warnings.len(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn texture_candidates_swap_known_extensions() {
        let candidates = texture_candidates(RelPath::parse("image/flags.png").unwrap());
        let names = candidates.iter().map(RelPath::display).collect::<Vec<_>>();

        assert_eq!(names, ["image/flags.png", "image/flags.webp", "image/flags.pkm"]);
    }

    #[test]
    fn resolves_textures_relative_to_the_xml_directory() {
        let (root, workspace) = open("texture-path", &[]);
        fs::create_dir_all(root.join("assets/image")).unwrap();
        fs::write(root.join("assets/image/image_flags_hd.webp"), []).unwrap();
        let xml = RelPath::parse("image/image_flags_hd.xml").unwrap();

        let found = resolve_texture(&workspace, xml.parent().as_ref(), "image_flags_hd.png")
            .unwrap()
            .unwrap();

        assert_eq!(found.display(), "image/image_flags_hd.webp");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sample_workspace_loads_army_atlases_when_configured() {
        let Ok(path) = std::env::var("EMODULE_SAMPLE_WORKSPACE") else {
            return;
        };
        let prepared = prepare_workspace(Path::new(&path), &EditorSettings::default()).unwrap();

        assert!(prepared.flags.is_some(), "sample workspace must provide army flags");
        assert!(prepared.battle.is_some(), "sample workspace must provide battle decorations");
    }

    #[test]
    fn parses_city_frame_names_case_insensitively() {
        let key = city_frame_key("building_3_2.PNG").unwrap();

        assert_eq!(key.kind, CityKind::Building);
        assert_eq!((key.level, key.appearance), (3, 2));
        assert!(city_frame_key("building_3_2.webp").is_none());
        assert!(city_frame_key("other_1_1.png").is_none());
    }

    #[test]
    fn reports_missing_language_file() {
        let (root, workspace) =
            open("missing", &[("stringtable_cn.ini", "battle_cityname_001=北京\n")]);
        let languages = ["cn".to_owned(), "de".to_owned()];
        let mut warnings = Vec::new();

        let loaded = load_city_names(&workspace, &languages, "de", &mut warnings);

        assert!(!loaded.loaded);
        assert_eq!(loaded.language, "de");
        assert_eq!(loaded.names.len(), 0);
        assert_eq!(warnings.len(), 1);

        let _ = fs::remove_dir_all(root);
    }
}
