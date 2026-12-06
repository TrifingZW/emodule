# EModule

世界征服者 4（WC4）地图编辑器，基于 Rust + Bevy 0.20。

## Workspace

编辑器不再内置游戏地图资源。启动后选择一个完整的 MOD 工作区：

- 解包 APK 根目录：`<root>/assets/...`
- 或直接选择 `assets` 目录：`<root>/stage/...`

```text
apk/
└─ assets/
   ├─ config/def_mapterrain.xml
   ├─ config/def_map.xml
   ├─ stage/*.btl
   ├─ world.bin
   ├─ terrain_hd.xml
   ├─ terrain_hd.webp
   ├─ plant_hd.xml / plant_hd.png
   ├─ buildings_hd.xml / buildings_hd.webp
   ├─ image/image_flags_hd.xml / image_flags_hd.webp
   ├─ battleres_hd.xml / battleres_hd.png
   ├─ stringtable_cn.ini
   ├─ map_land@2x.pkm
   └─ map_sea@2x.pkm
```

必需资源：

- `config/def_mapterrain.xml`
- 至少一个 `stage/*.btl`
- 一组可用的地形图集（`terrain_hd.xml` 优先，其次 `terrain.xml`）
- 每个场景使用的地图文件（由 `def_map.xml` 指向，或回退到 `world.bin`）

可选资源：

- `plant_hd.xml`、`buildings_hd.xml`：缺失时分别丢失植被或城市精灵
- `image/image_flags_hd.xml`、`battleres_hd.xml`：军队以国家旗帜令牌显示；缺失旗帜时仅显示国家色圆环，两者都缺失时不显示军队
- `stringtable_<lang>.ini`：城市名；支持 UTF-8/GB18030 与 BOM
- `map_land.png` / `map_sea.png`：编辑器底图覆盖
- 游戏原版 PKM 底图：`map_land@2x.pkm`、`map_sea@2x.pkm` 会直接解码

编辑器自身资源位于 `assets/editor`，包括 UI 字体、编辑器着色器、回退底图与光标；这些资源不会从 MOD 读取。发布时需将 `assets/editor` 放在可执行文件旁；`cargo run` 会从项目根目录读取。

## 界面迭代计划

每轮完成一条可操作路径，在现有 Bevy + Feathers 界面上直接迭代。不新增另一套主题、场景状态或文件写入入口。

| 轮次 | 交付 | 验收 |
| --- | --- | --- |
| 1 · 打开并找到场景 | 工作区首页、可筛选和分页的场景目录、地图工具条与文档状态栏 | 无工作区时不露出编辑控件；用解包根目录或 `assets` 打开同一 MOD；目录中能搜到第 2000 条之后的记录，旧格式和当前场景不触发打开请求 |
| 2 · 找到并编辑地块 | 坐标定位、检查器优先展示常改字段、说明只读原因与写回目标 | 能由坐标直达地块；可在共享地图与内嵌地形场景中识别实际写回文件；无选区或字段不可写时不提供无效操作 |
| 3 · 检查并安全提交修改 | 基于现有文档写入边界的撤销/重做与保存前变更摘要 | 修改、撤销、重做与脏标记一致；切换、关闭、外部修改冲突时不覆盖原文件；用示例 MOD 的副本验证保存后重载 |

每轮验收检查空状态、长路径、小窗口与键盘导航，并执行 `cargo fmt --all -- --check`、`cargo check --locked --all-targets` 和 `cargo test --locked --features dev`。实机流程先用只读方式浏览示例 MOD；涉及保存时只操作临时副本。

## 运行

```sh
cargo run --features dev
cargo run --features dev -- "D:/WorkSpace/apk"
cargo run --features dev -- "D:/WorkSpace/apk" stage/conquest5.btl
```

快捷键：

- `Ctrl+O`：打开 Workspace
- `Ctrl+Shift+O`：打开场景目录（按名称、路径或目录搜索，可仅显示兼容场景）
- `Ctrl+S`：保存当前场景
- `Ctrl+W`：关闭 Workspace
- `F5`：重新加载当前场景
- `PageUp` / `PageDown`：切换到上一个/下一个受支持场景

也可以把解包 APK 目录或 `assets` 目录拖入窗口。

## 发布

推送 `v*` 标签会触发 `.github/workflows/release.yml`：先检查格式、运行 Clippy 与测试，再为 Windows、Linux 和 macOS（Intel 与 Apple Silicon）构建发布包，并附上 SHA-256 校验文件上传到 GitHub Release。标签必须与 `Cargo.toml` 的版本一致（`v` + 版本号），否则校验阶段直接失败。发布采用「草稿 → 上传资产 → 公开」流程，首次发布任一步失败都不会留下公开的不完整版本；带 `-` 的预发布标签会自动标记为 prerelease。

```sh
# 假设 Cargo.toml 版本为 0.1.2
git tag v0.1.2
git push origin v0.1.2
```

发布包包含可执行文件、`assets/editor` 与 README，解压后可直接运行。在分支上手动触发时只保留工作流产物；从标签手动触发会更新该标签对应的 Release。

## 读取与保存

- 所有游戏文件通过同一个 Workspace 文件访问入口读取。
- 场景数据来自 `stage/*.btl`；地形数据来自场景内嵌地形或 `def_map.xml` 指向的地图文件（通常 `world.bin`）。
- 当前场景文件在外部被修改时会自动重载；若存在未保存修改，则只提示，不会覆盖。
- 保存前会验证原始二进制能被无损重新编码，并保留未识别的尾部数据。
- 保存采用临时文件 + 原子替换，并检查文件是否被外部程序修改。
- 地形编辑通常写回共享地图文件；地图序号为 0 的场景写回场景内嵌地形。省份、归属、城市、军队等编辑写回场景文件。
- 文件格式无法无损写回时，相关字段会自动禁用编辑并标记为只读。

## 兼容性说明

- 真实 MOD 的图集 XML 允许 `<Texture/>` + `<Images/>` 多顶层元素。
- `def_mapterrain.xml` 支持单文件 UTF-8 与 GB18030 混合编码。
- 地形 tile 可以没有 `image`（基础平原/海洋）。
- 支持 `terrain_hd` / `terrain` 等 HD/SD 图集回退与 `.png`/`.webp` 纹理扩展名探测。
- PKM 底图按 ETC1 解码；不支持的 PKM 格式会回退到编辑器底图。
- 地图序号为 0 的场景（event、generalstage、warzone 等）使用 `.btl` 内嵌地形；其余场景使用 `def_map.xml` 指向的地图文件（通常 `world.bin`）。
- 城市、军队等依附对象随地块编辑增量刷新；军队按地块归属显示对应国家的圆形旗帜令牌，无归属的地块不显示令牌，令牌圆环使用该国家的地图配色。
- 旗帜令牌是独立的渲染概念，可在地图任意位置复用；令牌与城市名称一样按视角缩放补偿，但最大不超过单个地块，远景下不会覆盖多个地块。
- 城市与军队坐标会按场景范围校验；布局不匹配的旧版场景会被拒绝加载，避免保存时写坏原始数据。
- 使用编辑器尚未识别的旧版布局的 `.btl` 会在场景浏览器中标记为“旧格式暂不支持”，不会破坏当前场景。
- 游戏位图字体、战术地图、JSON 全局数据编辑不在当前范围内。
- 自动变化监视仅覆盖当前场景与地图文件；图集/配置修改请使用“重新加载工作区”。
- 不支持直接打开 `.apk` 压缩包，也不支持“原版 + 部分补丁”叠加工作区；请选择完整解包目录。

## 设置

最近工作区、上次场景、语言、图集画质与城市名称显示保存在用户配置目录：

```text
%APPDATA%/TrifingZW/emodule/config/settings.toml
```

- `hide_city_names_when_zoomed_out`：视角拉远后隐藏城市名称（默认始终显示）。也可在视口工具栏勾选“远景隐藏城市名”即时切换。
- 设置使用原子写入；损坏的配置会备份后重置。编辑器不会向 MOD 目录写入会话元数据。
