# AICut 客户端

面向短视频运营、电商商家和品牌创作者的 Windows 桌面 AI 剪辑软件。Rust + [GPUI](https://crates.io/crates/gpui)。

界面按 Pixso「AICut 界面设计 v2」实现：深色 / 浅色两套主题，只有选中项和主按钮使用强调蓝。

## 下载测试版

每次推送到 `main`，GitHub Actions 会在 Windows 上编译：

1. 打开仓库的 **Actions** → 最新一次 **Windows build**
2. 在页面底部 **Artifacts** 下载 `aicut-windows-…`，解压后运行 `aicut.exe`
3. 同一页的 `screenshots-…` 是编译机上自动截的界面图

## 本地编译

```
cargo build --release
target\release\aicut.exe --theme light --screen home
```

`--screen` 可选：`home` `projects` `assets` `reference` `reference-adopted` `editor` `editor-music` `editor-original` `export` `export-progress` `export-done` `export-failed` `settings` `avatar`。

## 当前进度

- v0.5：「成片导出」弹窗（盖在编辑台上）：设置（首次导出选择是否备份到云端并记住）→ 导出中（进度、步骤、历史样片）→ 完成（打开本次成片、云备份单独显示进度）；云备份失败可重试。导出流程是模拟的，约 6 秒完成。
- v0.4.1：配乐授权说明长行换行、波形拉满轨道、字幕块超长显示省略号
- v0.4：「初剪编辑台」（素材 / 播放器 / 属性 + 字幕、画面、旁白、配乐四轨时间线）：点镜头切换、锁定/解锁、第 2 句「AI 改短 / 恢复原句」与越界提示；音频 → AI 配乐：三首候选同段试听、授权说明、仅授权确认后显示「可商用」、采用后只替换配乐轨。参考片页右栏不再被截断。
- v0.3：「参考片复刻」页（参考视频、补这一镜：现有实拍 / AI 补镜二选一并采用、镜头属性、分镜对照时间线；采用后「我的素材」轨补上、待补计数归零）
- v0.2：「素材与宣传任务」页（素材面板、片段搜索结果、原片回看、宣传任务、原片时间线；点选片段会联动播放器和时间线，可设为必用镜头）
- v0.1.1：修正侧栏账号信息换行、「下一步」箭头位置
- v0.1：窗口与自绘标题栏、深浅主题、首页、头像菜单、设置（常规，主题可切换）、四个流程页之间的导航
