//! 检查器面板场景。

use std::collections::HashSet;

use bevy::{
    clipboard::Clipboard,
    ecs::system::SystemParam,
    feathers::{
        containers::{group, group_body, group_header, pane, pane_body, pane_header},
        controls::{FeathersNumberInput, NumberInputStep, NumberInputValue},
        display::{caption, label_small},
        theme::{ThemeBackgroundColor, ThemeBorderColor, ThemeTextColor},
        tokens,
    },
    input_focus::{FocusCause, InputFocus},
    math::Rot2,
    picking::{
        Pickable,
        events::{PointerCancel, PointerClick, PointerDragEnd, PointerDragStart},
        pointer::PointerButton,
    },
    prelude::*,
    text::{EditableText, FontCx, LayoutCx, TextEdit, TextReadWriteMode},
    ui::{Overflow, OverflowAxis},
    ui_widgets::{ScrollArea, ValueChange},
    window::WindowFocused,
};

use crate::{
    state::{DetailsDirty, SelectedTile},
    wc4::{
        Attachment, DirtyTiles, StageDocument, TileSummary, attachments_at, cancel_edit,
        edit::{self, Target},
        field_names, finish_edit, preview_edit, replay_edit, tile_field_names, tile_summary,
    },
    workspace::WorkspaceNotice,
};

use super::{
    BORDER_WIDTH, INSPECTOR_WIDTH, SPACE_LG, SPACE_MD, SPACE_SM,
    menu::{EditGate, HistoryCommand},
};

/// 字段输入框宽度（逻辑像素）。
const FIELD_INPUT_WIDTH: f32 = 96.0;
/// 字段行高度（逻辑像素），与 Feathers 控件行高一致。
const FIELD_ROW_HEIGHT: f32 = 32.0;
/// 字段行的水平内边距（逻辑像素）。
const FIELD_ROW_PADDING: f32 = 4.0;
/// 字段行之间的间距（逻辑像素）。
const FIELD_ROW_GAP: f32 = 0.0;
/// 字段行圆角（逻辑像素），与 Feathers 输入框模板保持一致。
const FIELD_ROW_RADIUS: f32 = 0.0;
/// 分组标题栏高度（逻辑像素）。
const GROUP_HEADER_HEIGHT: f32 = 28.0;
/// 数字输入框的拖拽步长。
///
/// Feathers 以 `步长 × 0.01` 换算每像素的数值增量，默认整数步长需要拖动
/// 100 像素才改变 1；此处提高到 20，使 5 像素对应 1 个数值。
const FIELD_DRAG_STEP: f64 = 20.0;
/// 空串、单独符号或溢出的统一提示。
const INVALID_INPUT: &str = "请输入有效的 32 位整数，或按 Esc 取消";

/// 标记地块信息分组容器。
#[derive(Component, Clone, Default)]
pub(crate) struct TileGroup;

/// 标记地块信息列表容器。
#[derive(Component, Clone, Default)]
pub(crate) struct TileDetails;

/// 标记依附对象分组容器。
#[derive(Component, Clone, Default)]
pub(crate) struct AttachmentGroups;

/// 记录检查器分组折叠状态的持久容器。
#[derive(Component, Clone, Default)]
pub(crate) struct GroupCollapseState {
    /// 已折叠的分组标题。
    collapsed: HashSet<String>,
}

impl GroupCollapseState {
    /// 判断指定分组是否处于折叠状态。
    fn is_collapsed(&self, key: &str) -> bool {
        self.collapsed.contains(key)
    }
}

/// 分组标题栏的折叠交互信息。
#[derive(Component)]
struct GroupHeader {
    /// 持有折叠状态的持久容器。
    owner: Entity,
    /// 分组标题，用作状态键。
    key: String,
    /// 折叠主体的实体。
    body: Entity,
    /// 折叠指示符实体。
    marker: Entity,
}

/// 标记分组折叠指示符。
#[derive(Component, Clone, Default)]
struct GroupMarker;

/// 控件实体只用于回显和过滤迟到事件，历史只记录文档目标。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Input {
    root: Entity,
    epoch: u64,
    target: Target,
}

impl Input {
    /// 取旧控件绑定的场景格，不借用新选区定位。
    fn grid(self) -> IVec2 {
        match self.target {
            Target::Tile {
                grid,
                ..
            }
            | Target::Attachment {
                grid,
                ..
            } => grid,
        }
    }
}

/// 记录上次接收或主动回填的文本，光标和布局变化不算改字。
#[derive(Component)]
pub(crate) struct Field {
    input: Input,
    displayed: String,
}

impl Field {
    /// 回显也走同一个去重入口，先登记再交给 Feathers 排队。
    fn changed(&mut self, text: String) -> bool {
        if self.displayed == text {
            return false;
        }
        self.displayed = text;
        true
    }
}

/// 只有文本手势需要在非法终值时找回输入焦点。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Source {
    Text(Entity),
    Drag,
}

/// 一个尚未提交的输入手势；实值和起值由文档历史持有。
struct Gesture {
    input: Input,
    id: u64,
    source: Source,
    last: Option<i32>,
    error: Option<&'static str>,
}

/// Feathers 观察者只排队，不在回调中改变文档。
struct NumberChange {
    input: Input,
    value: i32,
    is_final: bool,
}

/// 单文档检查器会话，随文档成功替换或关闭而重置。
#[derive(Resource, Default)]
pub(crate) struct EditSession {
    next: u64,
    current: Option<Gesture>,
    values: Vec<NumberChange>,
    header: Option<Entity>,
    history: Option<(u64, HistoryCommand)>,
    /// 取消后忽略仍被按住的拖柄，直到下一次拖动开始。
    suppressed: Option<Input>,
}

impl EditSession {
    /// 有未结束的输入时不允许自动重载。
    pub(crate) fn active(&self) -> bool {
        self.current.is_some()
    }

    /// 非法草稿或应用失败时拒绝依赖终值的操作。
    pub(crate) fn blocked(&self) -> bool {
        self.problem().is_some()
    }

    /// 状态栏和工作区操作共用同一条拒绝原因。
    pub(crate) fn problem(&self) -> Option<&'static str> {
        self.current.as_ref().and_then(|gesture| gesture.error)
    }

    /// 同帧菜单与快捷键最多执行一条历史命令。
    pub(super) fn request_history(&mut self, epoch: u64, command: HistoryCommand) {
        self.history.get_or_insert((epoch, command));
    }

    /// 文档成功替换或关闭后丢弃旧手势、回执与草稿。
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// 在保存、取切换来源或换目标之前收尾；拒绝时不丢草稿。
    pub(crate) fn finish_for_action(
        &mut self,
        document: &mut StageDocument,
    ) -> Result<(), &'static str> {
        let Some(gesture) = &self.current else {
            return Ok(());
        };
        if gesture.input.epoch != document.epoch {
            return Err("编辑所属场景已更换");
        }
        if let Some(error) = gesture.error {
            return Err(error);
        }
        finish_edit(document);
        self.current = None;
        Ok(())
    }

    /// 首次拖动或真实改字分配手势号，换目标必须先成功结束旧手势。
    fn begin(
        &mut self,
        document: &mut StageDocument,
        input: Input,
        source: Source,
    ) -> Result<&mut Gesture, &'static str> {
        if input.epoch != document.epoch {
            return Err("编辑所属场景已更换");
        }
        if !self.current.as_ref().is_some_and(|g| g.input == input && g.source == source) {
            self.finish_for_action(document)?;
            self.next = self.next.wrapping_add(1);
        }
        let id = self.next;
        Ok(self.current.get_or_insert(Gesture {
            input,
            id,
            source,
            last: None,
            error: None,
        }))
    }

    /// 空串、单独符号和溢出只留在控件里；修正后可继续同一手势。
    fn preview(
        &mut self,
        document: &mut StageDocument,
        dirty: &mut DirtyTiles,
        input: Input,
        source: Source,
        value: Option<i32>,
    ) -> Result<i32, &'static str> {
        let gesture = self.begin(document, input, source)?;
        let Some(value) = value else {
            gesture.error = Some(INVALID_INPUT);
            return Err(INVALID_INPUT);
        };
        let result = if gesture.last == Some(value) && gesture.error.is_none() {
            edit::value(document, input.target).ok_or("编辑目标已失效")
        } else {
            preview_edit(document, dirty, input.epoch, gesture.id, input.target, value)
        };
        gesture.last = Some(value);
        gesture.error = result.err();
        result
    }

    /// 只有恢复成功才释放会话；仍在进行的拖动不能重新写回。
    fn cancel(
        &mut self,
        document: &mut StageDocument,
        dirty: &mut DirtyTiles,
    ) -> Result<(), &'static str> {
        let Some(gesture) = &mut self.current else {
            return Ok(());
        };
        if gesture.input.epoch != document.epoch {
            return Err("编辑所属场景已更换");
        }
        let input = gesture.input;
        let source = gesture.source;
        if let Err(error) = cancel_edit(document, dirty) {
            gesture.error = Some(error);
            return Err(error);
        }
        if source == Source::Drag {
            self.suppressed = Some(input);
        }
        self.current = None;
        Ok(())
    }
}

/// 构建检查器面板。
pub(super) fn inspector() -> impl Scene {
    bsn! {
        Node {
            width: px(INSPECTOR_WIDTH),
            height: percent(100),
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Stretch,
            min_height: px(0),
            padding: px(SPACE_LG),
            border: UiRect::left(px(BORDER_WIDTH)),
            overflow: Overflow::clip(),
        }
        ThemeBackgroundColor(tokens::WINDOW_BG)
        ThemeBorderColor(tokens::PANE_HEADER_BORDER)
        Children [
            @pane()
            Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                min_height: px(0),
                overflow: Overflow::clip(),
            }
            Children [
                @pane_header()
                Node {
                    border: UiRect::all(px(BORDER_WIDTH)),
                    border_radius: BorderRadius::ZERO,
                }
                Children [
                    @caption("Inspector")
                ]
                --
                @pane_body()
                Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    min_height: px(0),
                    border_radius: BorderRadius::ZERO,
                    padding: px(SPACE_MD),
                    row_gap: px(SPACE_MD),
                    overflow: Overflow {
                        x: OverflowAxis::Clip,
                        y: OverflowAxis::Scroll,
                    },
                }
                ScrollArea
                Children [
                    Node {
                        width: percent(100),
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        flex_shrink: 0.0,
                        row_gap: px(SPACE_MD),
                    }
                    Children [
                        Node {
                            display: Display::Flex,
                            flex_direction: FlexDirection::Column,
                            flex_shrink: 0.0,
                            row_gap: px(SPACE_MD),
                        }
                        TileGroup
                        GroupCollapseState::default()
                        --
                        Node {
                            display: Display::Flex,
                            flex_direction: FlexDirection::Column,
                            flex_shrink: 0.0,
                            row_gap: px(SPACE_MD),
                        }
                        AttachmentGroups
                        GroupCollapseState::default()
                    ]
                ]
            ]
        ]
    }
}

/// 构建字段分组：统一分组边框、标题栏与主体容器。
///
/// 返回分组根与主体容器，主体内容由调用方填充。
fn spawn_field_group(
    commands: &mut Commands,
    owner: Entity,
    title: impl Into<String>,
    collapsed: bool,
) -> (Entity, Entity) {
    let title = title.into();
    let display = if collapsed {
        Display::None
    } else {
        Display::Flex
    };
    let rotation = if collapsed {
        Rot2::turn_fraction(0.75)
    } else {
        Rot2::IDENTITY
    };

    let body = commands.spawn_scene(field_group_body(display)).id();
    let header = commands.spawn_scene(group_title(title.clone())).id();
    let marker = commands.spawn_scene(group_marker(rotation)).id();
    commands.entity(header).add_child(marker);
    commands.entity(header).insert(GroupHeader {
        owner,
        key: title,
        body,
        marker,
    });

    let group = commands.spawn_scene(field_group()).id();
    commands.entity(group).add_children(&[header, body]);

    (group, body)
}

/// 构建分组外壳：统一的分组边框与底色。
fn field_group() -> impl Scene {
    bsn! {
        @group()
        Node {
            border: px(2),
        }
    }
}

/// 构建分组标题栏：深色标题带、底部细分隔线与圆角顶边。
fn group_title(title: impl Into<String>) -> impl Scene {
    bsn! {
        @group_header()
        Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(SPACE_SM),
            min_height: px(GROUP_HEADER_HEIGHT),
            padding: UiRect::horizontal(px(SPACE_MD + FIELD_ROW_PADDING)),
            border: UiRect::all(px(0)),
            border_radius: BorderRadius::top(px(3)),
        }
        ThemeBackgroundColor(tokens::PANE_BODY_BG)
        ThemeBorderColor(tokens::GROUP_BORDER)
        Pickable::default()
        on(toggle_group)
        Children [
            @caption(title)
            Pickable::IGNORE
        ]
    }
}

/// 构建折叠指示符：以 UI 边框绘制矢量式 chevron，折叠时旋转为右向。
fn group_marker(rotation: Rot2) -> impl Scene {
    bsn! {
        Node {
            width: px(12),
            height: px(12),
            flex_shrink: 0.0,
            display: Display::Flex,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
        }
        GroupMarker
        Pickable::IGNORE
        UiTransform::from_rotation(rotation)
        Children [
            Node {
                width: px(6),
                height: px(6),
                border: UiRect::new(px(0), px(2), px(0), px(2)),
            }
            Pickable::IGNORE
            UiTransform::from_rotation(Rot2::turn_fraction(0.125))
            ThemeBorderColor(tokens::TEXT_DIM)
        ]
    }
}

/// 构建分组主体：等宽字段行、紧凑行距与统一内边距。
fn field_group_body(display: Display) -> impl Scene {
    bsn! {
        @group_body()
        Node {
            display: display,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Stretch,
            row_gap: px(FIELD_ROW_GAP),
            padding: UiRect::all(px(0)),
        }
    }
}

/// 鼠标按键按下期间不重建面板，避免拖拽过程中销毁正在交互的控件。
pub(crate) fn pointer_released(buttons: Res<ButtonInput<MouseButton>>) -> bool {
    buttons.get_pressed().next().is_none()
}

/// 根据选中地块重建地块信息与依附对象分组。
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_tile_details(
    selected: Res<SelectedTile>,
    document: Option<Res<StageDocument>>,
    tile_group: Query<(Entity, &GroupCollapseState), With<TileGroup>>,
    details: Query<Entity, With<TileDetails>>,
    groups: Query<(Entity, &GroupCollapseState), With<AttachmentGroups>>,
    session: Res<EditSession>,
    fields: Query<(), With<Field>>,
    parents: Query<&ChildOf>,
    mut focus: ResMut<InputFocus>,
    mut details_dirty: ResMut<DetailsDirty>,
    mut commands: Commands,
) {
    if session.active() {
        return;
    }
    let (Ok((tile_group, tile_state)), Ok((groups, group_state))) =
        (tile_group.single(), groups.single())
    else {
        return;
    };

    details_dirty.0 = false;
    if let Some(entity) = focus.get()
        && (fields.contains(entity) || parents.iter_ancestors(entity).any(|e| fields.contains(e)))
    {
        focus.clear();
    }

    let grid = selected.get();
    let (summary, attachments) = match (document.as_deref(), grid) {
        (Some(document), Some(grid)) => (
            tile_summary(&document.btl, &document.bin, grid),
            attachments_at(&document.btl, &document.bin, grid),
        ),
        _ => (None, Vec::new()),
    };

    let details = match details.single() {
        Ok(body) => body,
        Err(_) => {
            let (group, body) = spawn_field_group(
                &mut commands,
                tile_group,
                "地块属性",
                tile_state.is_collapsed("地块属性"),
            );
            commands.entity(tile_group).add_child(group);
            commands.entity(body).insert(TileDetails);
            body
        }
    };

    rebuild_details(&mut commands, details, summary.as_ref(), document.as_deref());
    rebuild_groups(&mut commands, groups, group_state, grid, document.as_deref(), &attachments);
}

/// 先登记点击，避免在本帧末字符生效前折叠或清焦。
fn toggle_group(click: On<PointerClick>, mut session: ResMut<EditSession>) {
    if click.button == PointerButton::Primary {
        session.header = Some(click.event_target());
    }
}

/// 分组的持久状态及对应的可见节点。
#[derive(SystemParam)]
pub(crate) struct Groups<'w, 's> {
    headers: Query<'w, 's, &'static GroupHeader>,
    bodies: Query<'w, 's, &'static mut Node>,
    markers: Query<'w, 's, &'static mut UiTransform, With<GroupMarker>>,
    owners: Query<'w, 's, &'static mut GroupCollapseState>,
}

/// 仅在旧手势成功收尾后切换分组。
fn apply_toggle(groups: &mut Groups, entity: Entity) {
    let Ok(header) = groups.headers.get(entity) else {
        return;
    };
    let Ok(mut body) = groups.bodies.get_mut(header.body) else {
        return;
    };
    let Ok(mut state) = groups.owners.get_mut(header.owner) else {
        return;
    };

    let collapsed = if state.collapsed.remove(&header.key) {
        false
    } else {
        state.collapsed.insert(header.key.clone());
        true
    };

    body.display = if collapsed {
        Display::None
    } else {
        Display::Flex
    };

    if let Ok(mut marker) = groups.markers.get_mut(header.marker) {
        marker.rotation = if collapsed {
            Rot2::turn_fraction(0.75)
        } else {
            Rot2::IDENTITY
        };
    }
}

/// 拖动只需本帧末值。回车及失焦也发 final，但它们的文本可能尚未排空。
fn on_field(change: On<ValueChange<i32>>, fields: Query<&Field>, mut session: ResMut<EditSession>) {
    let Ok(field) = fields.get(change.event_target()) else {
        return;
    };
    let input = field.input;
    let pending = session.values.last().is_some_and(|v| v.input == input && !v.is_final);
    if change.is_final && !pending && !session.dragging(input) {
        return;
    }
    let value = NumberChange {
        input,
        value: change.value,
        is_final: change.is_final,
    };
    if pending {
        session.values.pop();
    }
    session.values.push(value);
}

impl EditSession {
    /// 迟到的结束通知不能关闭别的控件或新的文本手势。
    fn dragging(&self, input: Input) -> bool {
        self.current.as_ref().is_some_and(|g| g.input == input && g.source == Source::Drag)
    }
}

/// 只处理检查器自己的文本队列，不提前消费搜索框等控件的输入。
#[derive(SystemParam)]
pub(crate) struct InspectorInputs<'w, 's> {
    fields: Query<'w, 's, (&'static mut Field, &'static NumberInputValue)>,
    texts:
        Query<'w, 's, (Entity, &'static ChildOf, &'static mut EditableText), Changed<EditableText>>,
    parents: Query<'w, 's, &'static ChildOf>,
    modes: Query<'w, 's, &'static TextReadWriteMode>,
    focus: ResMut<'w, InputFocus>,
    fonts: ResMut<'w, FontCx>,
    layout: ResMut<'w, LayoutCx>,
    clipboard: ResMut<'w, Clipboard>,
}

impl InspectorInputs<'_, '_> {
    /// 拖柄与文本框的后代都定位到同一个字段根节点。
    fn input(&self, entity: Entity) -> Option<Input> {
        std::iter::once(entity)
            .chain(self.parents.iter_ancestors(entity))
            .find_map(|e| self.fields.get(e).ok().map(|(field, _)| field.input))
    }

    /// 编辑模式中的拖动仅改变文字选区。
    fn scrubber(&self, entity: Entity) -> Option<Input> {
        let text = self.parents.get(entity).ok()?.parent();
        if self.modes.get(text).ok()? != &TextReadWriteMode::Static {
            return None;
        }
        self.input(text)
    }

    /// 原生桌面粘贴同步完成，必须在 Last 保存以及清焦之前消费本帧队列。
    fn read_text(
        &mut self,
        epoch: u64,
        ready: bool,
        session: &EditSession,
    ) -> Vec<(Input, Entity, Option<i32>)> {
        let active = session.current.as_ref().map(|g| g.input);
        let mut edits = Vec::new();
        for (entity, parent, mut text) in &mut self.texts {
            // 字段根可能隔着 Feathers 的文本框容器，与拖柄一样按祖先定位。
            let start = parent.parent();
            let Some(root) = std::iter::once(start)
                .chain(self.parents.iter_ancestors(start))
                .find(|&entity| self.fields.contains(entity))
            else {
                continue;
            };
            let Ok((mut field, number)) = self.fields.get_mut(root) else {
                continue;
            };
            let input = field.input;
            if input.epoch != epoch {
                continue;
            }
            // Feathers 再次点击拖柄会用旧数值覆盖非法草稿，只移除这对程序编辑。
            if session.blocked()
                && active == Some(input)
                && let [TextEdit::SelectAll, TextEdit::Insert(digits), TextEdit::MoveToPoint(_), ..] =
                    text.pending_edits.as_slice()
                && digits.as_str() == number.to_string()
            {
                text.pending_edits.drain(..2);
            }
            if !text.pending_edits.is_empty() || text.pending_paste.is_some() {
                text.apply_pending_edits(
                    &mut self.fonts,
                    &mut self.layout.0,
                    &mut self.clipboard,
                    |_| true,
                );
            }
            let raw = text.value().to_string();
            if raw == field.displayed {
                continue;
            }
            if !ready || (session.blocked() && active != Some(input)) {
                text.clear();
                text.queue_edit(TextEdit::Insert(field.displayed.as_str().into()));
                continue;
            }
            let value = raw.trim().parse::<i32>().ok();
            field.changed(raw);
            edits.push((input, entity, value));
        }
        // 同帧跨字段时，旧目标的末字符必须先于新目标提交。
        edits.sort_by_key(|(input, ..)| Some(*input) != active);
        edits
    }

    /// 先登记预期文本，避免 Feathers 的 Insert 回填再开启一次编辑。
    fn echo(&mut self, commands: &mut Commands, input: Input, stored: i32) {
        let Ok((mut field, number)) = self.fields.get_mut(input.root) else {
            return;
        };
        if field.input != input {
            return;
        }
        let value = NumberInputValue::I32(stored);
        if field.changed(stored.to_string()) || *number != value {
            commands.entity(input.root).try_insert(value);
        }
    }

    /// 非法终值不能因换格、切换焦点或 Enter 进入静态模式而消失。
    fn keep_draft(
        &mut self,
        gesture: &Gesture,
        selected: &mut SelectedTile,
        commands: &mut Commands,
    ) {
        *selected = SelectedTile::at(gesture.input.grid());
        let Source::Text(text) = gesture.source else {
            return;
        };
        let Ok(mode) = self.modes.get(text) else {
            return;
        };
        if *mode != TextReadWriteMode::Editable {
            commands.entity(text).try_insert(TextReadWriteMode::Editable);
        }
        if self.focus.get() != Some(text) {
            self.focus.set(text, FocusCause::Navigated);
        }
    }
}

/// Feathers 拖柄会停止冒泡，按拾取消息读取真实起止边界。
#[derive(SystemParam)]
pub(crate) struct EditEvents<'w, 's> {
    starts: MessageReader<'w, 's, PointerDragStart>,
    ends: MessageReader<'w, 's, PointerDragEnd>,
    cancels: MessageReader<'w, 's, PointerCancel>,
    windows: MessageReader<'w, 's, WindowFocused>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
}

/// 单帧统一处理文字、拖动和历史意图，先收末值，再收尾或取消，最后同步视图。
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_edits(
    document: Option<ResMut<StageDocument>>,
    mut dirty: ResMut<DirtyTiles>,
    mut session: ResMut<EditSession>,
    mut inputs: InspectorInputs,
    mut events: EditEvents,
    mut groups: Groups,
    gate: EditGate,
    mut selected: ResMut<SelectedTile>,
    mut details: ResMut<DetailsDirty>,
    mut commands: Commands,
) {
    let start = events
        .starts
        .read()
        .filter(|e| e.button == PointerButton::Primary)
        .filter_map(|e| inputs.scrubber(e.entity))
        .last();
    let end = events
        .ends
        .read()
        .filter(|e| e.button == PointerButton::Primary)
        .filter_map(|e| inputs.input(e.entity))
        .last();
    let cancel = events.cancels.read().filter_map(|e| inputs.input(e.entity)).last();
    let lost_window = events.windows.read().filter(|e| !e.focused).count() != 0;
    let header = session.header;
    let history = session.history;
    session.header = None;
    session.history = None;
    let mut values = std::mem::take(&mut session.values);
    let Some(mut document) = document else {
        // 文档已关闭，界面残留的会话没有可写入的目标。
        session.reset();
        return;
    };
    let epoch = document.epoch;
    if session.current.as_ref().is_some_and(|gesture| gesture.input.epoch != epoch) {
        // 成功换代后旧手势不属于现存文档，不能再写入或阻塞重建。
        session.reset();
        values.clear();
    }
    let ready = gate.ready();
    let texts = inputs.read_text(epoch, ready, &session);
    if !ready {
        return;
    }

    let mut echoes = Vec::new();
    for (input, text, value) in texts {
        let result = session.preview(&mut document, &mut dirty, input, Source::Text(text), value);
        if let Ok(stored) = result {
            echoes.push((input, stored));
        } else if session.current.as_ref().is_some_and(|g| g.input != input)
            && let Some(stored) = edit::value(&document, input.target)
        {
            echoes.push((input, stored));
        }
    }
    if let Some(input) = start.filter(|input| input.epoch == epoch) {
        session.suppressed = None;
        let _ = session.begin(&mut document, input, Source::Drag);
    }
    let mut final_drag = None;
    for NumberChange {
        input,
        value,
        is_final,
    } in values
    {
        if input.epoch != epoch
            || session.suppressed == Some(input)
            || inputs.fields.get(input.root).is_err()
            || (is_final && !session.dragging(input) && start != Some(input) && end != Some(input))
        {
            continue;
        }
        if let Ok(stored) =
            session.preview(&mut document, &mut dirty, input, Source::Drag, Some(value))
        {
            echoes.push((input, stored));
            if is_final {
                final_drag = Some(input);
            }
        }
    }

    let focused = inputs.focus.get().and_then(|e| inputs.input(e));
    let enter =
        events.keys.just_pressed(KeyCode::Enter) || events.keys.just_pressed(KeyCode::NumpadEnter);
    let escape = events.keys.just_pressed(KeyCode::Escape);
    let cancelled = escape || cancel.is_some_and(|input| session.dragging(input));
    let history = history.filter(|(requested, _)| *requested == epoch);
    if let Some(gesture) = &session.current {
        let input = gesture.input;
        let ended = match gesture.source {
            Source::Text(_) => focused != Some(input) || enter,
            Source::Drag => {
                final_drag == Some(input)
                    || end == Some(input)
                    || events.buttons.just_released(MouseButton::Left)
            }
        };
        if cancelled {
            if session.cancel(&mut document, &mut dirty).is_ok() {
                echoes.clear();
                if let Some(stored) = edit::value(&document, input.target) {
                    echoes.push((input, stored));
                }
                details.0 = true;
            }
        } else if ended
            || lost_window
            || header.is_some()
            || history.is_some()
            || selected.get() != Some(input.grid())
        {
            // 拒绝原因保留在会话中，由下方保护草稿并交给状态栏显示。
            let _ = session.finish_for_action(&mut document);
        }
    }
    for (input, stored) in echoes {
        inputs.echo(&mut commands, input, stored);
    }
    if let Some(gesture) = session.current.as_ref().filter(|g| g.error.is_some()) {
        inputs.keep_draft(gesture, &mut selected, &mut commands);
        return;
    }
    if focused.is_some() && (enter || escape || header.is_some() || lost_window) {
        inputs.focus.clear();
    }
    if cancelled {
        return;
    }
    if let Some(header) = header {
        apply_toggle(&mut groups, header);
    }
    if let Some((_, command)) = history
        && command.available(&gate, &session, &document)
    {
        match replay_edit(&mut document, &mut dirty, command == HistoryCommand::Redo) {
            Ok(()) => details.0 = true,
            Err(error) => commands.queue(move |world: &mut World| {
                world.resource_mut::<WorkspaceNotice>().set("无法回放编辑", error);
            }),
        }
    }
}

/// 重建地块信息列表。
fn rebuild_details(
    commands: &mut Commands,
    body: Entity,
    summary: Option<&TileSummary>,
    document: Option<&StageDocument>,
) {
    commands.entity(body).despawn_related::<Children>();

    let Some(summary) = summary else {
        let note = commands.spawn_scene(placeholder_label("在地图上点选地块")).id();
        commands.entity(body).add_child(note);
        return;
    };

    let mut rows = detail_rows(summary)
        .into_iter()
        .enumerate()
        .map(|(index, (label, value))| spawn_detail_row(commands, label, value, index % 2 == 1))
        .collect::<Vec<_>>();

    if let Some(document) = document {
        let mut read_only = false;
        for (field, name) in tile_field_names().iter().enumerate() {
            let target = Target::Tile {
                grid: summary.grid,
                field,
            };
            if let Some((row, editable)) =
                spawn_field_row(commands, document, target, name, rows.len())
            {
                read_only |= !editable;
                rows.push(row);
            }
        }

        if read_only {
            rows.push(
                commands.spawn_scene(placeholder_label("部分字段只读: 文件无法无损写回")).id(),
            );
        }
    }

    commands.entity(body).add_children(&rows);
}

/// 重建依附对象分组：每个实例对应一个分组。
fn rebuild_groups(
    commands: &mut Commands,
    container: Entity,
    collapse: &GroupCollapseState,
    grid: Option<IVec2>,
    document: Option<&StageDocument>,
    attachments: &[Attachment],
) {
    commands.entity(container).despawn_related::<Children>();

    let (Some(grid), Some(document)) = (grid, document) else {
        return;
    };

    if attachments.is_empty() {
        let note = commands.spawn_scene(placeholder_label("此地块没有依附对象")).id();
        commands.entity(container).add_child(note);
        return;
    }

    let groups = attachments
        .iter()
        .map(|&attachment| {
            let title = format!("{} #{}", attachment.kind.label(), attachment.ordinal());
            let collapsed = collapse.is_collapsed(&title);
            spawn_attachment_group(
                commands, container, title, collapsed, document, grid, attachment,
            )
        })
        .collect::<Vec<_>>();

    commands.entity(container).add_children(&groups);
}

/// 构建单个依附实例的分组。
fn spawn_attachment_group(
    commands: &mut Commands,
    owner: Entity,
    title: String,
    collapsed: bool,
    document: &StageDocument,
    grid: IVec2,
    attachment: Attachment,
) -> Entity {
    let (group, body) = spawn_field_group(commands, owner, title, collapsed);
    let mut rows = Vec::new();

    for (field, name) in field_names(attachment.kind).iter().enumerate() {
        let target = Target::Attachment {
            grid,
            attachment,
            field,
        };
        if let Some((row, _)) = spawn_field_row(commands, document, target, name, rows.len()) {
            rows.push(row);
        }
    }

    if rows.is_empty() {
        rows.push(commands.spawn_scene(placeholder_label("无可编辑字段")).id());
    }

    commands.entity(body).add_children(&rows);

    group
}

/// 地块和依附对象都按文档字段定义读取、判定权限。
fn spawn_field_row(
    commands: &mut Commands,
    document: &StageDocument,
    target: Target,
    name: &'static str,
    index: usize,
) -> Option<(Entity, bool)> {
    let value = edit::value(document, target)?;
    let striped = index % 2 == 1;
    if !edit::writable(document, target) {
        return Some((spawn_detail_row(commands, name, value.to_string(), striped), false));
    }
    let label = commands.spawn_scene(field_label(name)).id();
    let root = commands.spawn_scene(field_input(value)).id();
    commands.entity(root).try_insert(Field {
        input: Input {
            root,
            epoch: document.epoch,
            target,
        },
        displayed: value.to_string(),
    });
    Some((spawn_row(commands, &[label, root], striped), true))
}

/// 构建行容器，交替行使用弱化底色区分相邻条目。
fn spawn_row(commands: &mut Commands, children: &[Entity], striped: bool) -> Entity {
    let row = commands
        .spawn(Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: px(SPACE_MD),
            min_height: px(FIELD_ROW_HEIGHT),
            border_radius: BorderRadius::all(px(FIELD_ROW_RADIUS)),
            padding: UiRect::all(px(4)),
            ..default()
        })
        .id();

    if striped {
        commands.entity(row).insert(ThemeBackgroundColor(tokens::PANE_BODY_BG));
    }

    commands.entity(row).add_children(children);

    row
}

/// 固定输入宽度，覆盖 Feathers 模板的自动伸展。
fn field_input(value: i32) -> impl Scene {
    bsn! {
        @FeathersNumberInput
        NumberInputValue::I32(value)
        NumberInputStep(FIELD_DRAG_STEP)
        Node {
            width: px(FIELD_INPUT_WIDTH),
            flex_grow: 0.0,
            flex_shrink: 0.0,
        }
        on(on_field)
    }
}

/// 构建字段标签：弱化颜色、单行显示并在超出时裁剪。
fn field_label(text: &'static str) -> impl Scene {
    bsn! {
        @label_small(text)
        ThemeTextColor(tokens::TEXT_DIM)
        TextLayout::no_wrap()
        Node {
            flex_grow: 1.0,
            min_width: px(0),
            padding: UiRect::left(px(FIELD_ROW_PADDING)),
            overflow: Overflow::clip(),
        }
    }
}

/// 构建只读字段值：单行显示并在超出时裁剪。
fn value_label(text: String) -> impl Scene {
    bsn! {
        @label_small(text)
        TextLayout::no_wrap()
        Node {
            min_width: px(0),
            padding: UiRect::right(px(FIELD_ROW_PADDING)),
            overflow: Overflow::clip(),
        }
    }
}

/// 构建空状态提示。
fn placeholder_label(text: &'static str) -> impl Scene {
    bsn! {
        @label_small(text)
        ThemeTextColor(tokens::TEXT_DIM)
        Node {
            padding: UiRect::axes(px(FIELD_ROW_PADDING), px(SPACE_SM)),
        }
    }
}

/// 将地块摘要格式化为只读字段行。
fn detail_rows(summary: &TileSummary) -> [(&'static str, String); 3] {
    let features = [(summary.water, "Water"), (summary.road, "Road"), (summary.coast, "Coast")]
        .into_iter()
        .filter_map(|(enabled, label)| enabled.then_some(label))
        .collect::<Vec<_>>();

    [
        ("Grid", format!("{}, {}", summary.grid.x, summary.grid.y)),
        ("Map", format!("{}, {}", summary.map.x, summary.map.y)),
        (
            "Features",
            if features.is_empty() {
                "—".to_owned()
            } else {
                features.join(", ")
            },
        ),
    ]
}

/// 构建单个只读字段行。
fn spawn_detail_row(
    commands: &mut Commands,
    label: &'static str,
    value: String,
    striped: bool,
) -> Entity {
    let label = commands.spawn_scene(field_label(label)).id();
    let value = commands.spawn_scene(value_label(value)).id();

    spawn_row(commands, &[label, value], striped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wc4::AttachmentKind;

    /// 构造一个尚未绑定界面实体的输入。
    fn input(target: Target) -> Input {
        Input {
            root: Entity::PLACEHOLDER,
            epoch: 3,
            target,
        }
    }

    /// 旧控件只按绑定的目标定位，不借用当前选区。
    #[test]
    fn input_grid_follows_its_bound_target() {
        let grid = IVec2::new(4, 9);
        let tile = input(Target::Tile {
            grid,
            field: 0,
        });
        let attachment = input(Target::Attachment {
            grid,
            attachment: Attachment {
                kind: AttachmentKind::City,
                index: 1,
            },
            field: 2,
        });

        assert_eq!(tile.grid(), grid);
        assert_eq!(attachment.grid(), grid);
    }

    /// 只有文本真正变化才登记，用于过滤初始化和程序回填。
    #[test]
    fn field_change_ignores_identical_echoes() {
        let mut field = Field {
            input: input(Target::Tile {
                grid: IVec2::ZERO,
                field: 0,
            }),
            displayed: "-".to_owned(),
        };

        assert!(!field.changed("-".to_owned()));
        assert!(field.changed(String::new()));
        assert_eq!(field.displayed, "");
    }

    /// 同帧最多保留第一个历史请求，重置后旧草稿和抑制状态一并清除。
    #[test]
    fn history_request_is_first_wins_and_reset_clears_state() {
        let target = Target::Tile {
            grid: IVec2::ZERO,
            field: 0,
        };
        let mut session = EditSession::default();
        session.request_history(1, HistoryCommand::Undo);
        session.request_history(2, HistoryCommand::Redo);
        assert_eq!(session.history, Some((1, HistoryCommand::Undo)));

        session.values.push(NumberChange {
            input: input(target),
            value: 7,
            is_final: true,
        });
        session.header = Some(Entity::PLACEHOLDER);
        session.suppressed = Some(input(target));
        session.reset();

        assert!(session.history.is_none());
        assert!(session.header.is_none());
        assert!(session.values.is_empty());
        assert!(session.suppressed.is_none());
        assert!(!session.active());
        assert!(!session.blocked());
    }

    /// 仅非法草稿阻塞依赖终值的动作，并共用同一条提示。
    #[test]
    fn error_gesture_blocks_and_reports_the_same_reason() {
        let mut session = EditSession {
            current: Some(Gesture {
                input: input(Target::Tile {
                    grid: IVec2::ZERO,
                    field: 0,
                }),
                id: 1,
                source: Source::Drag,
                last: Some(2),
                error: None,
            }),
            ..Default::default()
        };

        assert!(session.active());
        assert!(!session.blocked());
        assert_eq!(session.problem(), None);

        session.current.as_mut().unwrap().error = Some(INVALID_INPUT);
        assert!(session.blocked());
        assert_eq!(session.problem(), Some(INVALID_INPUT));
    }
}
