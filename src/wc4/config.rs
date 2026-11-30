//! WC4 地图配置与城市名称表。

use std::collections::HashMap;

use serde::Deserialize;

use crate::workspace::error::WorkspaceError;

/// 地形图集配置。
#[derive(Debug, Default, Deserialize)]
pub(crate) struct TerrainXml {
    /// 真实 MOD 使用 `<terrains>` 作为单根容器。
    #[serde(rename = "terrains", default)]
    pub(crate) root: TerrainList,
}

impl TerrainXml {
    /// 返回全部地形定义。
    pub(crate) fn terrains(&self) -> &[Terrain] {
        &self.root.terrains
    }
}

/// 地形容器。
#[derive(Debug, Default, Deserialize)]
pub(crate) struct TerrainList {
    /// 全部地形定义。
    #[serde(rename = "terrain", default)]
    pub(crate) terrains: Vec<Terrain>,
}

/// 一种地形的图集切片定义。
#[derive(Debug, Deserialize)]
pub(crate) struct Terrain {
    /// 地形类型编号。
    #[serde(rename = "@terrain")]
    pub(crate) terrain: i32,
    /// 该地形各变体对应的图集切片。
    #[serde(rename = "tile", default)]
    pub(crate) tiles: Vec<Tile>,
}

/// 地形变体的图集切片。
#[derive(Debug, Deserialize)]
pub(crate) struct Tile {
    /// 变体编号。
    #[serde(rename = "@idx")]
    pub(crate) idx: i32,
    /// 图集中对应的图片名称；基础地形可以没有图片。
    #[serde(rename = "@image", default)]
    pub(crate) image: Option<String>,
}

/// 图集切片配置。
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ImageXml {
    /// 图集纹理声明。
    #[serde(rename = "Texture", default)]
    pub(crate) texture: Option<TextureRef>,
    /// 全部图集切片。
    #[serde(rename = "Images", default)]
    pub(crate) images: Option<ImageList>,
}

/// 图集纹理声明。
#[derive(Debug, Deserialize)]
pub(crate) struct TextureRef {
    /// 声明的纹理文件名。
    #[serde(rename = "@name")]
    pub(crate) name: String,
}

/// 图集切片列表。
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ImageList {
    /// 全部图集切片。
    #[serde(rename = "Image", default)]
    pub(crate) images: Vec<ImageInfo>,
}

impl ImageXml {
    /// 返回全部图集切片。
    pub(crate) fn infos(&self) -> &[ImageInfo] {
        self.images.as_ref().map_or(&[], |images| images.images.as_slice())
    }
}

/// 图集中的单张图片。
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ImageInfo {
    /// 图片名称，用于与地形配置匹配。
    #[serde(rename = "@name")]
    pub(crate) name: String,
    /// 图片在纹理中的左上角 X。
    #[serde(rename = "@x")]
    pub(crate) x: i32,
    /// 图片在纹理中的左上角 Y。
    #[serde(rename = "@y")]
    pub(crate) y: i32,
    /// 图片宽度。
    #[serde(rename = "@w")]
    pub(crate) w: i32,
    /// 图片高度。
    #[serde(rename = "@h")]
    pub(crate) h: i32,
    /// 锚点 X。
    #[serde(rename = "@refx")]
    pub(crate) refx: i32,
    /// 锚点 Y。
    #[serde(rename = "@refy")]
    pub(crate) refy: i32,
}

/// 城市编号到名称的映射。
#[derive(Clone, Debug, Default)]
pub(crate) struct CityNames(HashMap<i16, String>);

impl CityNames {
    /// 返回指定编号的城市名称。
    pub(crate) fn name(&self, id: i16) -> Option<&str> {
        self.0.get(&id).map(String::as_str)
    }

    /// 返回城市名数量。
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// 城市名称在城市名称表中的键前缀。
const CITY_NAME_PREFIX: &str = "battle_cityname_";

/// 解析城市名称表。
pub(crate) fn parse_city_names(
    bytes: &[u8],
    path: &std::path::Path,
) -> Result<(CityNames, Vec<String>), WorkspaceError> {
    let decoded = crate::workspace::text::decode(bytes, path)
        .map_err(|error| WorkspaceError::at(error.path, error.message))?;
    let ini = ini::Ini::load_from_str(&decoded.text)
        .map_err(|error| WorkspaceError::at(path, error.to_string()))?;
    let names = ini
        .section::<String>(None)
        .map(|properties| {
            properties
                .iter()
                .filter_map(|(key, value)| {
                    let id = key.strip_prefix(CITY_NAME_PREFIX)?.parse::<i16>().ok()?;

                    Some((id, value.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();

    Ok((CityNames(names), decoded.warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn city_names_accept_zero_padded_ids_and_bom() {
        let bytes = b"\xEF\xBB\xBFbattle_cityname_001=\xE5\x8C\x97\xE4\xBA\xAC\nbattle_cityname_x=\xE6\x97\xA0\xE6\x95\x88\nother=\xE5\xBF\xBD\xE7\x95\xA5\n";
        let (names, warnings) =
            parse_city_names(bytes, std::path::Path::new("stringtable.ini")).unwrap();

        assert_eq!(names.name(1), Some("北京"));
        assert_eq!(names.name(2), None);
        assert!(warnings.is_empty());
    }

    #[test]
    fn terrain_tiles_without_images_are_accepted() {
        let xml = "<terrains><terrain terrain=\"0\"><tile idx=\"0\"/></terrain><terrain terrain=\"2\"><tile idx=\"0\" image=\"desert.png\"/></terrain></terrains>";
        let (terrain, _): (TerrainXml, _) = crate::workspace::text::parse_xml(
            xml.as_bytes(),
            std::path::Path::new("def_mapterrain.xml"),
        )
        .unwrap();

        assert_eq!(terrain.terrains()[0].tiles[0].image, None);
        assert_eq!(terrain.terrains()[1].tiles[0].image.as_deref(), Some("desert.png"));
    }
}
