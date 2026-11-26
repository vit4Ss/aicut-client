# AICut 客户端

面向短视频运营、电商商家和品牌创作者的 Windows 桌面 AI 剪辑软件。Rust + [GPUI](https://crates.io/crates/gpui)。

界面按 Pixso「AICut 界面设计 v2」实现：深色 / 浅色两套主题，只有选中项和主按钮使用强调蓝。

## 下载测试版

每次推送到 `main`，GitHub Actions 会在 Windows 上跑单元测试、编译并打包：

1. 打开仓库的 **Actions** → 最新一次 **Windows build**
2. 在页面底部 **Artifacts** 下载 `aicut-windows-…`，解压后运行 `aicut.exe`（`ffmpeg` 文件夹要和它放在一起）
3. 同一页的 `screenshots-…` 是编译机上自动截的界面图（其中 `real-*` 是用样片走完真实导入流程后截的）

## 数据位置

- 项目：`文档\AICut\Projects\<项目 id>\project.json`
- 缩略图、胶片条、波形缓存：`%LOCALAPPDATA%\AICut\cache`
- 设置：`%APPDATA%\AICut\settings.json`
- 设置环境变量 `AICUT_HOME` 可以把以上三者都放到指定目录（测试用）

## 代码结构

- `src/core/`：与界面无关的核心——数据模型、项目存储、FFmpeg 素材分析、本地快速初剪，都有单元测试（`cargo test`，会调用本机 FFmpeg）
- `src/ai/`：AI 服务层。`types.rs` 是后端接口的数据结构，`client.rs` 是 HTTP 客户端（有用本地模拟服务器的测试），接口约定见 `docs/后端接口.md`
- `src/project_ops.rs`：项目操作、导入、后台分析队列
- `src/screens/`：各页面；`assets_real.rs` 是接入真实数据的素材页，其余流程页仍是示例数据
- `src/widgets/text_input.rs`：文本输入框（支持中文输入法、选择、复制粘贴）

## 本地编译

```
cargo build --release
target\release\aicut.exe --theme light --screen home
```

`--screen` 可选：`home` `projects` `assets` `reference` `reference-adopted` `editor` `editor-music` `editor-original` `export` `export-progress` `export-done` `export-failed` `settings` `avatar`。

## 当前进度

- v0.6.1：预留后端接口。src/ai/ 定义 AI 服务层和 8 个后端接口的数据结构（docs/后端接口.md），设置「AI 与云端」可填写后端地址和访问令牌并测试连接；生成初剪改走这一层：配置了后端调 /v1/cut/plan，否则用本地规则
- v0.6：开始接入真实功能。项目新建 / 打开 / 重命名 / 删除并保存到磁盘；导入本地视频、图片、音频（文件对话框或拖进窗口），FFmpeg 读取信息、生成封面 / 胶片条 / 波形、按镜头切换自动切片段；素材页改用真实数据，可搜索、设必用镜头、用系统播放器打开原片；宣传任务可输入并随项目保存；本地快速初剪（AI 接入前）。Windows 包内附 FFmpeg（LGPL）。主题设置会记住。
- v0.5：「成片导出」弹窗（盖在编辑台上）：设置（首次导出选择是否备份到云端并记住）→ 导出中（进度、步骤、历史样片）→ 完成（打开本次成片、云备份单独显示进度）；云备份失败可重试。导出流程是模拟的，约 6 秒完成。
- v0.4.1：配乐授权说明长行换行、波形拉满轨道、字幕块超长显示省略号
- v0.4：「初剪编辑台」（素材 / 播放器 / 属性 + 字幕、画面、旁白、配乐四轨时间线）：点镜头切换、锁定/解锁、第 2 句「AI 改短 / 恢复原句」与越界提示；音频 → AI 配乐：三首候选同段试听、授权说明、仅授权确认后显示「可商用」、采用后只替换配乐轨。参考片页右栏不再被截断。
- v0.3：「参考片复刻」页（参考视频、补这一镜：现有实拍 / AI 补镜二选一并采用、镜头属性、分镜对照时间线；采用后「我的素材」轨补上、待补计数归零）
- v0.2：「素材与宣传任务」页（素材面板、片段搜索结果、原片回看、宣传任务、原片时间线；点选片段会联动播放器和时间线，可设为必用镜头）
- v0.1.1：修正侧栏账号信息换行、「下一步」箭头位置
- v0.1：窗口与自绘标题栏、深浅主题、首页、头像菜单、设置（常规，主题可切换）、四个流程页之间的导航
