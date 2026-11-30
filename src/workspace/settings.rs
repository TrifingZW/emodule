//! 编辑器设置与最近工作区。

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};

use super::{layout, rel_path::RelPath};

/// 资源画质偏好。
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AtlasQuality {
    /// 优先完整 HD，其次 SD。
    #[default]
    Auto,
    /// 优先 HD。
    Hd,
    /// 优先 SD。
    Sd,
}

impl AtlasQuality {
    /// 返回所有可选项。
    pub(crate) const ALL: [Self; 3] = [Self::Auto, Self::Hd, Self::Sd];

    /// 返回展示名称。
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Hd => "HD",
            Self::Sd => "SD",
        }
    }
}

/// 最近打开的工作区记录。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WorkspaceRecord {
    /// 用户选择的目录。
    pub(crate) path: PathBuf,
    /// 资源根目录。
    pub(crate) assets_root: PathBuf,
    /// 展示名称。
    pub(crate) name: String,
    /// 上次打开的场景。
    pub(crate) last_stage: Option<RelPath>,
    /// 最近打开时间（Unix 秒）。
    pub(crate) last_opened: u64,
}

/// 编辑器持久设置。
#[derive(Clone, Debug, Deserialize, Resource, Serialize)]
pub(crate) struct EditorSettings {
    /// 配置版本。
    #[serde(default = "settings_version")]
    pub(crate) version: u32,
    /// 启动时自动恢复的工作区。
    #[serde(default)]
    pub(crate) last_workspace: Option<PathBuf>,
    /// 城市名语言代码。
    #[serde(default = "default_language")]
    pub(crate) language: String,
    /// 图集画质偏好。
    #[serde(default)]
    pub(crate) atlas_quality: AtlasQuality,
    /// 视角拉远后隐藏城市名称。
    #[serde(default)]
    pub(crate) hide_city_names_when_zoomed_out: bool,
    /// 最近工作区。
    #[serde(default)]
    pub(crate) workspaces: Vec<WorkspaceRecord>,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            version: settings_version(),
            last_workspace: None,
            language: default_language(),
            atlas_quality: AtlasQuality::default(),
            hide_city_names_when_zoomed_out: false,
            workspaces: Vec::new(),
        }
    }
}

impl EditorSettings {
    /// 返回最近工作区上限。
    const MAX_RECENT: usize = 10;

    /// 按资源根更新记录，并移动到最近位置。
    pub(crate) fn remember(
        &mut self,
        path: PathBuf,
        assets_root: PathBuf,
        name: String,
        stage: Option<RelPath>,
    ) {
        let id = layout::workspace_id(&assets_root);

        self.workspaces.retain(|record| layout::workspace_id(&record.assets_root) != id);
        self.workspaces.insert(
            0,
            WorkspaceRecord {
                path: path.clone(),
                assets_root,
                name,
                last_stage: stage,
                last_opened: unix_now(),
            },
        );
        self.workspaces.truncate(Self::MAX_RECENT);
        self.last_workspace = Some(path);
    }

    /// 更新指定工作区的上次场景。
    pub(crate) fn set_last_stage(&mut self, assets_root: &Path, stage: Option<RelPath>) {
        let id = layout::workspace_id(assets_root);

        if let Some(record) = self
            .workspaces
            .iter_mut()
            .find(|record| layout::workspace_id(&record.assets_root) == id)
        {
            record.last_stage = stage;
        }
    }

    /// 返回指定工作区记录中的上次场景。
    pub(crate) fn last_stage(&self, assets_root: &Path) -> Option<RelPath> {
        let id = layout::workspace_id(assets_root);

        self.workspaces
            .iter()
            .find(|record| layout::workspace_id(&record.assets_root) == id)
            .and_then(|record| record.last_stage.clone())
    }

    /// 关闭工作区时清除自动恢复目标。
    pub(crate) fn forget_last_workspace(&mut self) {
        self.last_workspace = None;
    }
}

/// 设置存储位置。
#[derive(Clone, Debug, Resource)]
pub(crate) struct SettingsStore {
    /// 配置文件路径。
    pub(crate) path: PathBuf,
}

impl SettingsStore {
    /// 解析当前平台的配置位置。
    pub(crate) fn discover() -> Self {
        let base = directories::ProjectDirs::from("io", "TrifingZW", "emodule")
            .map(|directories| directories.config_dir().to_path_buf())
            .or_else(|| {
                std::env::current_exe().ok().and_then(|path| path.parent().map(Path::to_path_buf))
            })
            .unwrap_or_else(|| PathBuf::from("."));

        Self {
            path: base.join("settings.toml"),
        }
    }

    /// 读取设置；损坏文件会被备份并使用默认值。
    pub(crate) fn load(&self) -> EditorSettings {
        let Ok(bytes) = fs::read(&self.path) else {
            return EditorSettings::default();
        };
        if bytes.len() > 1024 * 1024 {
            let backup = self.path.with_file_name(format!("settings.toml.bak-{}", unix_now()));
            let _ = fs::rename(&self.path, backup);
            eprintln!("编辑器设置文件超过 1 MB，已备份并重置");
            return EditorSettings::default();
        }

        match toml::from_str::<EditorSettings>(&String::from_utf8_lossy(&bytes)) {
            Ok(settings) => settings,
            Err(error) => {
                let backup = self.path.with_file_name(format!("settings.toml.bak-{}", unix_now()));
                let _ = fs::rename(&self.path, backup);
                eprintln!("读取编辑器设置失败，已备份损坏文件: {error}");
                EditorSettings::default()
            }
        }
    }

    /// 保存设置。
    pub(crate) fn save(&self, settings: &EditorSettings) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }

        let text = toml::to_string_pretty(settings)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        let temp = self.path.with_extension("toml.tmp");

        fs::write(&temp, text)?;
        fs::rename(&temp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;

        Ok(())
    }
}

/// 默认语言与配置版本。
fn default_language() -> String {
    "cn".to_owned()
}

const fn settings_version() -> u32 {
    1
}

/// 返回 Unix 秒。
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_recent_workspaces_without_duplicates() {
        let mut settings = EditorSettings::default();
        let stage = RelPath::parse("stage/a.btl").unwrap();

        settings.remember(
            PathBuf::from("D:/mod"),
            PathBuf::from("D:/mod/assets"),
            "mod".to_owned(),
            Some(stage),
        );
        settings.remember(
            PathBuf::from("D:/mod"),
            PathBuf::from("D:/mod/assets"),
            "mod".to_owned(),
            None,
        );

        assert_eq!(settings.workspaces.len(), 1);
        assert!(settings.workspaces[0].last_stage.is_none());
    }

    #[test]
    fn serializes_settings_round_trip() {
        let settings = EditorSettings::default();
        let text = toml::to_string_pretty(&settings).unwrap();
        let parsed: EditorSettings = toml::from_str(&text).unwrap();

        assert_eq!(parsed.language, "cn");
        assert_eq!(parsed.atlas_quality, AtlasQuality::Auto);
        assert!(!parsed.hide_city_names_when_zoomed_out);
    }

    #[test]
    fn missing_hide_city_names_setting_defaults_to_visible() {
        let settings: EditorSettings = toml::from_str("language = \"cn\"").unwrap();

        assert!(!settings.hide_city_names_when_zoomed_out);
    }
}
