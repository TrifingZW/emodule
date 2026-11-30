//! Workspace 场景、地图与语言目录。

use std::{cmp::Ordering, collections::BTreeMap, fs, path::Path};

use bevy::prelude::Resource;
use bincode::config;
use serde::Deserialize;

use super::{error::WorkspaceError, layout::Workspace, rel_path::RelPath, text};
use crate::wc4::{Btl, btl_data::Master};

/// 场景文件头信息。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StageHeader {
    /// BTL 版本。
    pub(crate) version: i32,
    /// 地图序号。
    pub(crate) map_index: i32,
    /// 地图宽。
    pub(crate) width: i32,
    /// 地图高。
    pub(crate) height: i32,
}

/// 场景目录项。
#[derive(Clone, Debug)]
pub(crate) struct StageEntry {
    /// 相对资源根的路径。
    pub(crate) path: RelPath,
    /// 文件名（不含扩展名）。
    pub(crate) name: String,
    /// 所属目录（相对 stage 根）。
    pub(crate) category: String,
    /// 文件大小。
    pub(crate) size: u64,
    /// 文件头信息。
    pub(crate) header: Option<StageHeader>,
    /// 当前编辑器是否能完整解析该场景格式。
    pub(crate) supported: bool,
}

/// 地图表中的一项。
#[derive(Clone, Debug)]
pub(crate) struct MapEntry {
    /// 地图序号。
    pub(crate) id: i32,
    /// 地图名称。
    pub(crate) name: String,
    /// 地图文件。
    pub(crate) file: RelPath,
    /// 像素宽度（仅记录）。
    pub(crate) pixel_width: i32,
    /// 像素高度（仅记录）。
    pub(crate) pixel_height: i32,
}

/// 地图表。
#[derive(Clone, Debug, Default)]
pub(crate) struct MapCatalog {
    /// 地图列表。
    pub(crate) maps: BTreeMap<i32, MapEntry>,
    /// 是否使用了 `world.bin` 回退。
    pub(crate) fallback: bool,
}

impl MapCatalog {
    /// 按场景的地图序号解析地图。
    pub(crate) fn resolve(&self, index: i32) -> Result<MapEntry, WorkspaceError> {
        if let Some(map) = self.maps.get(&index) {
            return Ok(map.clone());
        }

        if index == 0
            && let Some(map) = self.maps.get(&1)
        {
            return Ok(map.clone());
        }

        if self.maps.len() == 1
            && let Some(map) = self.maps.values().next()
        {
            return Ok(map.clone());
        }

        Err(WorkspaceError::new(format!(
            "无法解析地图序号 {index}，可用序号: {:?}",
            self.maps.keys().collect::<Vec<_>>()
        )))
    }

    /// 返回地图文件列表。
    pub(crate) fn files(&self) -> impl Iterator<Item = &MapEntry> {
        self.maps.values()
    }
}

/// Workspace 目录内容。
#[derive(Clone, Debug, Default, Resource)]
pub(crate) struct WorkspaceCatalog {
    /// 场景列表。
    pub(crate) stages: Vec<StageEntry>,
    /// 可用语言代码。
    pub(crate) languages: Vec<String>,
    /// 扫描期间的非致命问题。
    pub(crate) warnings: Vec<String>,
}

/// 递归遍历场景目录的最大深度，避免 junction 或软链接成环。
const MAX_STAGE_DEPTH: usize = 16;

/// 扫描 Workspace 的场景与语言。
pub(crate) fn scan(workspace: &Workspace) -> Result<WorkspaceCatalog, WorkspaceError> {
    let mut stages = Vec::new();
    let mut warnings = Vec::new();
    let stage_root = workspace.assets_root.join("stage");

    collect_stages(workspace, &stage_root, &stage_root, 0, &mut stages, &mut warnings);
    stages.sort_by(|left, right| natural_compare(&left.path.display(), &right.path.display()));

    if stages.len() > 10_000 {
        warnings.push(format!("场景数量超过上限，仅保留前 10000 个（共 {} 个）", stages.len()));
        stages.truncate(10_000);
    }

    let mut languages = Vec::new();
    match fs::read_dir(&workspace.assets_root) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let Some(code) =
                    name.strip_prefix("stringtable_").and_then(|name| name.strip_suffix(".ini"))
                else {
                    continue;
                };

                if !code.is_empty() && code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                    languages.push(code.to_ascii_lowercase());
                }
            }
        }
        Err(error) => warnings.push(format!("无法扫描语言表: {error}")),
    }
    languages.sort();
    languages.dedup();

    Ok(WorkspaceCatalog {
        stages,
        languages,
        warnings,
    })
}

/// 递归收集场景文件。
fn collect_stages(
    workspace: &Workspace,
    root: &Path,
    directory: &Path,
    depth: usize,
    stages: &mut Vec<StageEntry>,
    warnings: &mut Vec<String>,
) {
    if depth > MAX_STAGE_DEPTH {
        warnings.push(format!("场景目录层级超过上限，已跳过: {}", directory.display()));
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(format!("无法读取场景目录 {}: {error}", directory.display()));
            return;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            warnings.push(format!("无法读取文件类型: {}", path.display()));
            continue;
        };

        if file_type.is_symlink() {
            continue;
        }

        if file_type.is_dir() {
            collect_stages(workspace, root, &path, depth + 1, stages, warnings);
            continue;
        }

        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("btl"))
        {
            continue;
        }

        let Ok(metadata) = entry.metadata() else {
            warnings.push(format!("无法读取文件信息: {}", path.display()));
            continue;
        };

        let Ok(relative) = path.strip_prefix(&workspace.assets_root) else {
            continue;
        };
        let Ok(relative) = RelPath::from_path(relative) else {
            warnings.push(format!("场景路径不合法: {}", path.display()));
            continue;
        };

        let category = path
            .strip_prefix(root)
            .ok()
            .and_then(|path| path.parent())
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let name = path
            .file_stem()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| relative.display());
        let (header, supported) = read_stage(&path, warnings);
        stages.push(StageEntry {
            path: relative,
            name,
            category,
            size: metadata.len(),
            header,
            supported,
        });
    }
}

/// 读取场景文件头并判断格式是否受支持。
fn read_stage(path: &Path, warnings: &mut Vec<String>) -> (Option<StageHeader>, bool) {
    let Ok(metadata) = fs::metadata(path) else {
        warnings.push(format!("无法读取场景文件信息: {}", path.display()));
        return (None, false);
    };
    if metadata.len() > super::MAX_FILE_SIZE {
        warnings.push(format!("场景文件超过 512 MB 上限: {}", path.display()));
        return (None, false);
    }
    let Ok(bytes) = fs::read(path) else {
        warnings.push(format!("无法读取场景文件: {}", path.display()));
        return (None, false);
    };
    let header = bincode::decode_from_slice::<Master, _>(
        &bytes,
        config::standard().with_fixed_int_encoding(),
    )
    .ok()
    .map(|(master, _)| StageHeader {
        version: master.btl_version,
        map_index: master.map_index,
        width: master.map_width,
        height: master.map_height,
    });
    let supported = Btl::parse(&bytes).is_ok();

    (header, supported)
}

/// 解析地图表。
pub(crate) fn load_maps(workspace: &Workspace) -> (MapCatalog, Vec<String>) {
    let map_config = match RelPath::parse("config/def_map.xml") {
        Ok(path) => path,
        Err(_) => return (fallback_maps(), Vec::new()),
    };

    if !workspace.exists(&map_config) {
        return (fallback_maps(), vec!["未找到 config/def_map.xml，已回退到 world.bin".to_owned()]);
    }

    match text::read_xml::<MapDocument>(workspace, &map_config) {
        Ok((document, mut warnings)) => {
            let mut catalog = MapCatalog::default();

            for map in document.root.maps {
                let Ok(file) = RelPath::parse(&map.file) else {
                    warnings.push(format!("地图 {} 的文件路径不合法: {}", map.id, map.file));
                    continue;
                };
                let file = match workspace.find(&file) {
                    Some(found) => found,
                    None => file,
                };

                catalog.maps.insert(
                    map.id,
                    MapEntry {
                        id: map.id,
                        name: map.name,
                        file,
                        pixel_width: map.width,
                        pixel_height: map.height,
                    },
                );
            }

            if catalog.maps.is_empty() {
                warnings.push("def_map.xml 中没有有效地图，已回退到 world.bin".to_owned());
                return (fallback_maps(), warnings);
            }

            (catalog, warnings)
        }
        Err(error) => (fallback_maps(), vec![format!("{error}；已回退到 world.bin")]),
    }
}

/// 构建默认地图表。
fn fallback_maps() -> MapCatalog {
    let Ok(file) = RelPath::parse("world.bin") else {
        return MapCatalog {
            maps: BTreeMap::new(),
            fallback: true,
        };
    };
    let mut maps = BTreeMap::new();
    maps.insert(
        1,
        MapEntry {
            id: 1,
            name: "world".to_owned(),
            file,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    MapCatalog {
        maps,
        fallback: true,
    }
}

/// 地图表 XML。
#[derive(Debug, Deserialize)]
struct MapDocument {
    #[serde(rename = "maps", default)]
    root: MapList,
}

/// 地图容器。
#[derive(Debug, Default, Deserialize)]
struct MapList {
    #[serde(rename = "map", default)]
    maps: Vec<MapXml>,
}

/// 地图 XML 项。
#[derive(Debug, Deserialize)]
struct MapXml {
    #[serde(rename = "@id")]
    id: i32,
    #[serde(rename = "@name", default)]
    name: String,
    #[serde(rename = "@file")]
    file: String,
    #[serde(rename = "@w", default)]
    width: i32,
    #[serde(rename = "@h", default)]
    height: i32,
}

/// 自然排序比较，保证 conquest2 排在 conquest10 之前。
fn natural_compare(left: &str, right: &str) -> Ordering {
    let left = left.to_ascii_lowercase();
    let right = right.to_ascii_lowercase();
    let mut left = left.chars().peekable();
    let mut right = right.chars().peekable();

    loop {
        match (left.peek(), right.peek()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(left_char), Some(right_char)) => {
                if left_char.is_ascii_digit() && right_char.is_ascii_digit() {
                    let left_number = take_number(&mut left);
                    let right_number = take_number(&mut right);

                    match left_number.cmp(&right_number) {
                        Ordering::Equal => {}
                        order => return order,
                    }
                } else {
                    match left_char.cmp(right_char) {
                        Ordering::Equal => {
                            left.next();
                            right.next();
                        }
                        order => return order,
                    }
                }
            }
        }
    }
}

/// 读取连续数字。
fn take_number(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> u64 {
    let mut value = String::new();

    while let Some(character) = chars.peek().copied() {
        if !character.is_ascii_digit() {
            break;
        }

        chars.next();
        value.push(character);
    }

    value.parse().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_handles_numeric_segments() {
        let mut values = vec!["conquest10", "conquest2", "conquest1"];

        values.sort_by(|left, right| natural_compare(left, right));

        assert_eq!(values, ["conquest1", "conquest2", "conquest10"]);
    }

    #[test]
    fn map_catalog_falls_back_for_zero_and_single_maps() {
        let catalog = fallback_maps();

        assert_eq!(catalog.resolve(1).unwrap().id, 1);
        assert_eq!(catalog.resolve(0).unwrap().id, 1);
        assert_eq!(catalog.resolve(9).unwrap().id, 1);
    }
}
