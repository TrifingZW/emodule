# 编辑器回退资源

这些文件仅用于 MOD 缺失对应资源时保证编辑器仍可显示地图，不属于游戏资源。

- `map_land.png`：由原版 `map_land@2x.pkm` 解出的 1024×1024 陆地底图。
- `map_sea.png`：由原版 `map_sea@2x.pkm` 解出的 1024×1024 海洋底图。
- `cursor.png`：从原版 `anim_status.png` 精灵表中裁剪出的单帧地块光标（148×129）。

MOD 若在 assets 根目录提供 `map_land.png`/`map_sea.png`，会优先使用 MOD 的覆盖图。
MOD 的 `map_land@2x.pkm` / `map_sea@2x.pkm` 也会被直接解码；解码失败时才回退到这里。

这些回退图片由原版资源解码或裁剪而来，仅用于 MOD 缺失对应资源时保证编辑器可用；请勿再把其他原版资源复制到编辑器目录，正常渲染必须完全使用 MOD 资源。
