//! 编辑器状态，以及保持控件与状态同步的观察者。

use bevy::{prelude::*, ui_widgets::ValueChange};

use crate::{wc4::StageDocument, workspace::EditorSettings};

/// 编辑器与视图设置。
#[derive(Resource, Clone, Copy)]
pub(crate) struct EditorState {
    show_grid: bool,
    fixed_line_width: bool,
    show_provinces: bool,
    show_countries: bool,
}

impl Default for EditorState {
    /// 创建初始编辑器状态。
    fn default() -> Self {
        Self {
            show_grid: false,
            fixed_line_width: false,
            show_provinces: false,
            show_countries: false,
        }
    }
}

impl EditorState {
    /// 返回视口网格是否启用。
    pub(crate) const fn grid_enabled(&self) -> bool {
        self.show_grid
    }

    /// 返回覆盖层线宽是否固定为屏幕像素。
    ///
    /// `true` 时线宽不随视角缩放，`false` 时按世界尺寸固定并与地图一同缩放，
    /// 对网格、省界与国界同时生效。
    pub(crate) const fn line_width_fixed(&self) -> bool {
        self.fixed_line_width
    }

    /// 返回省界是否启用。
    pub(crate) const fn province_boundaries_enabled(&self) -> bool {
        self.show_provinces
    }

    /// 返回国界是否启用。
    pub(crate) const fn country_boundaries_enabled(&self) -> bool {
        self.show_countries
    }
}

/// 当前选中的地块。
///
/// 坐标为地图网格坐标（列、行），与网格换算模块的输出保持一致；
/// `None` 表示未选中任何地块。
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectedTile(Option<IVec2>);

/// 检查器内容待刷新标记。
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct DetailsDirty(pub(crate) bool);

/// 判断检查器是否需要刷新。
pub(crate) fn details_dirty(dirty: Res<DetailsDirty>) -> bool {
    dirty.0
}

impl SelectedTile {
    /// 创建选中指定地块的状态。
    pub(crate) const fn at(tile: IVec2) -> Self {
        Self(Some(tile))
    }

    /// 返回选中的网格坐标，未选中时返回 `None`。
    pub(crate) const fn get(self) -> Option<IVec2> {
        self.0
    }
}

/// 在选中地块或场景文档变化时推动检查器刷新。
pub(crate) fn sync_details_revision(
    selected: Res<SelectedTile>,
    document: Option<Res<StageDocument>>,
    mut last_epoch: Local<Option<u64>>,
    mut dirty: ResMut<DetailsDirty>,
) {
    let epoch = document.as_deref().map(|document| document.epoch);

    if selected.is_changed() || *last_epoch != epoch {
        *last_epoch = epoch;
        dirty.0 = true;
    }
}

/// 标记远景隐藏城市名称复选框。
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct HideCityNamesToggle;

/// 更新网格可见性。
pub(crate) fn on_grid_change(change: On<ValueChange<bool>>, mut state: ResMut<EditorState>) {
    state.show_grid = change.value;
}

/// 更新覆盖层线宽是否固定。
pub(crate) fn on_line_width_change(change: On<ValueChange<bool>>, mut state: ResMut<EditorState>) {
    state.fixed_line_width = change.value;
}

/// 更新省界可见性。
pub(crate) fn on_province_change(change: On<ValueChange<bool>>, mut state: ResMut<EditorState>) {
    state.show_provinces = change.value;
}

/// 更新国界可见性。
pub(crate) fn on_country_change(change: On<ValueChange<bool>>, mut state: ResMut<EditorState>) {
    state.show_countries = change.value;
}

/// 更新城市名称远景隐藏设置。
pub(crate) fn on_hide_city_names_change(
    change: On<ValueChange<bool>>,
    mut settings: ResMut<EditorSettings>,
) {
    settings.hide_city_names_when_zoomed_out = change.value;
}
