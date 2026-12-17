# egui 迁移决策备忘 · G1 已确认，G2 待人工验收

## Phase 2 原生工作区（2026-12-14）

- 已移除 `src-tauri/`。旧后端 38 个 Rust 文件中，19 个原样复用，17 个适配，入口和托盘由 `tinggao`、`tinggao-ui` 接管。`tinggao-core` 统一处理窗口和 MCP 的任务队列。旧前端已从主线移除，仅保留在 `archive/tauri-vue` 存档分支。
- 2026-12-14 本轮 UI 完成后，本机 Windows GNU 锁定依赖验证：Core 224/224、UI 13/13；严格 Clippy `-D warnings` 与 Release 构建均通过。原生窗口通过辅助功能树确认标题和五个设置页；视觉截图、拉伸、DPI、真实密钥流程仍未验证。详见[验证范围](verification.md)。

## 已批准的新架构（2026-12-15；实现状态以验证记录为准）

- **优先级**：安全与高性能优先，其次是功能健壮性。
- **存储**：用户数据根目录保持 `%APPDATA%\com.tinggao.assistant`。新版使用 `settings.v2.dpapi`（整份设置文档使用 Windows DPAPI 加密）、`history.v2.dpapi`（DPAPI 加密）和 `prompts.v2.json`（原子写入）。新版不读取、解密或迁移旧 `config.json`（含 `ENC:` Key）、`business.v1.dpapi`、`history.v1.dpapi` 或 `prompts.json`；旧文件保留，不删除。
- **类型与外部接口**：Core/UI 内部使用强类型请求、状态和结果；MCP JSON-RPC 是外部边界，工具在适配层映射到 Core 类型；2026-12-16 按用户要求移除 `wait` 工具，`task` 增加 `status` 动作返回轻量 `TaskSummary`（不含正文和分片），终态后用 `records`/`export` 取详情；`capabilities.current` 返回当前生效的 `provider`/`model`/`polish`，`providers`/`qwen`/`mimo` 保持静态能力目录。2026-12-16 按用户要求移除 MCP 工作区/默认输出目录配置与 SSE 配置字段：`submit` 每次必填 `paths` 与 `output_dir`，`export` 可覆写输出目录；按用户要求移除应用侧路径/链接/媒体头安全校验（由 agent 权限管理负责），保留输入存在性检查、输出目录创建与重名自动改名。详细工具契约见 [MCP 使用说明](mcp.md)。2026-12-17 起 MiMo 与 Qwen Flash 的并发/RPM 拆分为 `mimo_concurrency`/`mimo_rpm`/`qwen_concurrency`/`qwen_rpm` 独立配置，两个模型各持独立限流器并分别维护 60 秒 RPM 滑动窗口；官方 Qwen ASR 限流表仅列 600 RPM、未列 TPM/并发，MiMo 规范为 100 RPM/10K TPM，应用仅按并发与 RPM 限流。
- **流式 history**：为优先性能，保留稀疏持久化边界，不新增周期性 checkpoint。导入/关键操作、首次 `processing` → `transcribing` 转换及任务终态触发落盘；普通流式 delta 只累积在内存，不应触发全量 DPAPI 写盘；终态要求立即保存。2026-12-16 Windows CI run #46 的单元测试与构建已通过；50,000 字符长文本的运行时帧间隔、写入次数与延迟未做性能压测，仍待补充实测。
- **发布与验收**：Windows x64 `setup.exe` 由 CI 生成；2026-12-16 run #46 已生成并上传 artifact `tinggao-setup-rewrite-egui`（zip 4,261,795 字节，内含 `tinggao-setup.exe` 4,274,746 字节；未发布正式 Release）。G2 尚未通过，需用户独立完成并确认真实密钥的导入、转写、规整和导出流程。
- 截至 2026-12-16，源码已采用 v2 设置/历史/提示词存储；Core/UI 队列、记录、设置、提示词与内部任务事件使用强类型，MCP JSON-RPC 保持在外部适配边界。普通流式 delta 不标记 history dirty；关键操作和终态触发保存，不新增周期性 checkpoint。2026-12-16 Windows MSVC CI run #46 已通过 check/test/Clippy/Release、RustSec 与 NSIS 安装器验收（Core 224/224、UI 17/17）。

## 听稿 UI 设计规范与实现状态（2026-12-15 重建）

### 产品与文案

- 显示品牌为「听稿」；用户数据根目录保持 `%APPDATA%\com.tinggao.assistant`，存储文件名与格式按上方已批准架构更新，不读取或迁移旧文件。MCP 外部接口使用 JSON-RPC 工具；2026-12-16 起移除 `wait` 工具并新增 `task status` 轻量状态查询，同时移除工作区/默认输出目录与 SSE 配置字段，每次调用由客户端直接传入路径与输出目录，内部 Core/UI 已强类型化，当前实现状态见[验证范围](verification.md)。
- 面向桌面音视频转写与文稿整理；主要路径为导入 → 转写 → 检查原文 → 按需规整 → 导出。语气简短、事实明确；动作放按钮，状态与错误不塞进按钮文案，不显示队列、revision、RPC 等内部术语。
- 颜色之外必须有文字状态；长路径放详情/提示，错误给出可理解原因；密钥只显示配置状态，不回显。

### 布局与交互规则

- 默认窗口 1200×800，最小 960×640；保留 Windows 原生标题栏。顶栏 48 pt、底栏 26 pt；左侧栏固定 280 pt，左右分隔线不可拖动；剩余宽度给右侧工作区。
- 设置按钮固定在左侧栏底部；点击后右侧工作区平铺显示设置页（连续分区：主题、转文字、规整、提示词、MCP、日志），不使用弹窗/遮罩；关闭按钮或再次点击设置返回工作区。
- 应用根背景与原生 Windows 标题栏颜色严格同步：暗色 `#202020`、亮色 `#F3F3F3`；工具栏、侧栏、状态栏与工作区使用同一窗口色，层次由边框与 elevated/hover/overlay token 表现。
- 字体对齐旧版 Tauri：Segoe UI（Proportional）+ Consolas（Monospace），中文回退 Microsoft YaHei（再回退 SimHei/SimSun）。
- 视觉 token 沿用旧 Tauri/Vue 的暗亮色板、13/12/11 px 字号体系、36 pt 表单控件、30 pt 常规按钮、26 pt 卡片操作按钮、24 pt 工作区按钮、4/6/8/12 圆角，以及 120/200/250 ms cubic-out 动效；用 egui 原生 `animate_bool` / `animate_value` 与自绘组件实现 hover/press/focus 过渡、状态点 pulse/fade、进度条 shimmer、卡片/设置页淡入、复制已复制反馈和 Toast 滑入淡出。
- 工具栏仅保留导入按钮、导入提示与居中选中文件 badge（文件名 + 等宽时长标签）；文件列表含搜索框、文件卡片（选中左侧 3px 蓝条、hover/selected 过渡、状态点与进度 shimmer、错误提示、转写/暂停/续写/停止规整/AI 规整/导出操作菜单）、空态和拖入 overlay；工作区按单/双栏显示转写原文/AI 规整、36 pt 标题栏、复制/已复制 1.5s、回到底部、60/8 滞回自动跟随、输出路径折叠区及安全本地 Markdown 样式；设置页无内容最大宽度限制，纵向字段与全宽控件左右对齐铺满右侧工作区，边框/输入框/次级文字对比度在亮暗主题提高；热词改为每行“词语 权重”的多行文本，SSE 固定启用不提供复选框。
- 原文与规整稿分开复制、滚动和导出；Markdown 仅解析本地字符串，不启用 HTML、图片获取或外链打开；纯文本走快速路径。
- 设置页保留异步保存、revision 冲突处理、密码输入只显示状态并清理内存密钥；Qwen 官方地址固定，SSE 固定启用且设置页不提供关闭选项，设置与 MCP 不再包含 `region` / `workspace_id` / `base_url` / `workspace` / `output_dir` / `sse` 字段；Qwen 请求固定启用 SSE，语种提示不再作为全局配置，改为点击文件“转写”/“重新转写”时在弹窗中按任务选择（选择随任务记录保存，恢复/重试沿用）；切换转写模型自动保存，百炼 API Key 旁提供“保存密钥”，缺少 Key 时错误信息指明当前保存的服务商与模型；MCP `polish` 显式传 `prompt_id` 仅对本次规整生效，不改变当前选中提示词，需切换选中项时单独调用 `prompts select`；MCP 已移除 `wait` 工具，日常状态查询使用 `task action="status"` 的轻量摘要，终态后再取 `records` 详情或导出。MCP 工作区限制与应用侧路径安全校验均已移除，文件访问权限由 agent 权限管理负责。

### 验证边界

2026-12-16 本机 Windows GNU 锁定依赖验证：Core 224/224、UI 17/17、`cargo check --workspace --all-targets` 与严格 Clippy `-D warnings` 通过。提交 `e832bb4` 的 Windows MSVC CI run #46 通过自动测试、严格 Clippy、Release 构建、RustSec 审计与 NSIS 安装器验收并产出 `setup.exe` artifact；本机用 PrintWindow/UI Automation 核对主窗口、底部设置按钮、平铺设置页、关闭返回与主题切换，并像素核对暗色/亮色标题栏与背景一致（`#202020` / `#F3F3F3`）；静默安装 run #44 CI 包后复测设置页通过，确认全局“语种提示”字段已移除，点击“转写”弹出按文件“指定语种提示”弹窗（自动识别/最多 4 个语种/开始转写/取消），MCP 设置区不再出现工作区目录、默认输出目录与 SSE 选项；静默安装 run #45 包并用已安装程序 `--mcp` 实测：`tools/list` 共 13 个工具且不含 `wait`，`task` 支持 `status`，状态摘要不含正文/分片，`records` 返回完整正文；静默安装 run #46 包并用已安装程序 `--mcp` 实测 `capabilities.current` 的 `provider`/`model`/`polish` 与 `settings` 一致（qwen / qwen-audio-3.1-asr-flash / bailian qwen3.8-flash），静态 `providers`/`qwen`/`mimo` 保留。窗口拉伸/最大化、多显示器 DPI、拖放、真实导入→转写→规整→导出 GUI 流程、长文本帧时间、空闲工作集和 G2 真实密钥流程仍未验证，G2 尚未通过。详细状态见[验证范围](verification.md)。本设计规范不等价于验收通过。

## G0 迁移盘点与设计决策（历史记录）

> 以下清单以迁移前本地 main `608b766` 加未提交的 Qwen/MCP 工作区为基准；命令清单、框架符号和行号只用于追溯旧代码，不描述当前文件结构。
>
> **已撤销的旧发布说明**：旧版 README 对 1.1.4 的“Releases 直接下载原始 EXE、不是 ZIP”描述及其 Release/tag 操作流程不再是本分支发布指引。本分支由 CI 生成 NSIS `setup.exe`；2026-12-16 run #46 已产出 artifact（未发布正式 Release）。现行目标与状态以上方“已批准的新架构”为准。
>
> 本节其余内容是迁移过程的分析与当时授权记录，不构成当前推送、合并或发布授权。

## 命令清单（位置均为 src-tauri/src 下的宏行号，按 C > B > A 归类）
递归扫描 Rust 文件 15,648 行（换行计数）；40 个命令，lib.rs:62 注册 40 个不同名字，双向差集均为空。
A（6）：去宏后不依赖框架；不代表无网络 I/O。
- commands/capabilities.rs 79 get_capabilities；commands/prompts.rs 75 builtin_default_content。
- commands/config.rs 117 get_providers、126 detect_provider、143 get_default_prompt、154 fetch_custom_models。
B（33）：依赖 State、AppHandle、事件、窗口或路径。
- commands/config.rs 19 load_config、27 set_theme、37 set_slice_seconds、47 set_asr_provider、57 set_polish_selection、70 set_provider_key、83 upsert_custom_provider、95 delete_custom_provider、107 set_logging_enabled。
- commands/prompts.rs 9 load_prompts、23 create_prompt、36 update_prompt、50 delete_prompt、56 reorder_prompts、68 select_prompt、81 open_prompt_dir。
- commands/transcribe.rs 115 cancel_task、185 pause_task、221 cleanup_file_temp、272 resume_transcription、547 process_and_transcribe。
- commands/chat.rs 40 start_chat；commands/fs.rs 15 get_audio_duration、150 get_log_status、157 open_log_dir。
- business.rs 65 business_get、92 business_set、102 history_get、111 history_save、118 job_export、132 business_reply。
- tray.rs 26 hide_main_window、32 show_main_window。
C（1）：commands/fs.rs 103 export_file 使用 dialog:115。两个 open_*_dir 在 Windows 直接调用 Explorer，并非 opener 插件。

## 框架符号索引（不重复上述宏，连续组装逻辑按范围列出）
- lib.rs:44,48–62,105–166：Manager、Builder、opener/dialog/single-instance、状态和运行事件；tray.rs:4–9,15–23,27–35,39–74,78–128：App、窗口、菜单、图标、Theme、tauri::Result。
- commands/config.rs:9,21,29,39,49,59,72,85,97,109：State；commands/fs.rs:5–6,16,23,105,115,151,158；commands/prompts.rs:4,10–14,25,30,38,44,51–52,58,62,69–70,82–83。
- commands/chat.rs:6,42,70–71,92,141,165,191；commands/transcribe.rs:8,25,34,82,117,124,187,193,223,228,274,281,342,549,565–566,658；state.rs:8,77,87,125,140,370,376。
- config.rs:6,182–183,191,196–197,316；config_store.rs:17,171；ffmpeg_exe.rs:77,80,84（只替换资源目录注入，不动校验和转码）。
- business.rs:6,31,37,45,66,93,97–98,103,112,119,133–134,150–151,159；outputs.rs:10,208,302。
- tools.rs:5–6,70–72,77,80,88–90,109,130,149,164（含非命令确认框）；mcp/mod.rs:11,30–33,80；mcp/rpc.rs:3,26,44。
- src-tauri/build.rs:23 tauri_build；Cargo.toml:16,19–22。未检出 tauri::test、mock_app/context/builder 或 tauri::Error。
- `rg -n 'tauri::|tauri_plugin|tauri_build' src-tauri/src src-tauri/build.rs` 对应的直接引用未涉及 api、audio、wav_codec、qwen、endpoint、dpapi、log、rate_limiter、prompt_store、task、mcp/pipe；api 与 qwen 依赖自有 Emitter。

## 决策与风险
1. 最高：business.rs / tools.rs 当前以事件回调 src/stores/business.ts:162,269,288,386,431。FIFO、去重、终态、历史和自动导出需逐项等价移植到 core；不能只删前端。旧业务测试先移植再删。
2. 次高：commands/transcribe.rs / state.rs 的暂停交接、runId、generation、sequence、片内说话人及结果先于完成事件，必须保持顺序。
3. 第三：ffmpeg_exe.rs / 打包。迁移资源根时保留安装态路径、SHA-256、图标、manifest 与 Windows 门禁，不能仅删 tauri_build。
- 选 Tokio 有界 mpsc 单消费者串行处理业务命令，oneshot 回执；AppState 由 Arc 共享，沿用现有锁和事务。业务不等待 UI，合并进度通知，终态与正文可从 core 快照恢复。UI 线程 drain 并请求重绘；不用可能 lag 丢消息的 broadcast 承载唯一结果。
- **历史出包决定**：当时选择独立 NSIS `setup.exe`，计划由 CI 打包原生 EXE 与资源并在隔离目录静默安装验收；当前已由 2026-12-16 run #46 产出 artifact 且未发布，目标与状态见上方已批准架构。
- **已撤销的旧数据兼容建议**：迁移初期曾建议沿用旧 DPAPI 历史和旧配置迁移。新架构已明确不读取或迁移 `config.json` / `ENC:`、`business.v1.dpapi`、`history.v1.dpapi`、`prompts.json`；旧文件保留不删除。MCP 功能仍保留；2026-12-16 按用户要求移除 `wait` 并新增 `task status` 轻量状态查询（详见 [MCP 使用说明](mcp.md)）。
- `gh release list` 和 `git ls-remote` 确认正式版标签为 [1.1.4](https://github.com/Bronzesakon/TingGao/releases/tag/1.1.4)（无 v，引用 12eb3bf）。仅使用该版安装包做资源对照，不以 latest 替代。
- G0 已获确认，从 main 切出 rewrite/egui。本次迁移允许用 E 盘 Rust 工具链本地编译运行，同时推送分支执行 CI。未授权合并或发布。
- 2026-12-14 用户确认 G1 通过，指出原型界面简陋。该确认仅允许进入 Phase 2，不代表外观或内存达标。G2 须独立确认：工作区无 Tauri、全量测试通过，真实密钥完成导入、转写、规整、导出。

## Phase 1 实测（2026-12-14）
- `4f3d925` 的 [Windows CI](https://github.com/Bronzesakon/TingGao/actions/runs/49195025965) 通过：依赖及 Markdown 特性检查、测试、Clippy `-D warnings`、Release 构建、原型上传。本机测试 4/4 通过。
- 本机 Release 运行 `spike/egui/verify.ps1`：预热后追加 500 个完整 Markdown 块，每块 100 汉字，目标间隔 50 ms。两轮均为 50,000 汉字、25.001 秒，最多同时渲染 4 块。未覆盖任意位置断开的 Markdown 片段。
- 复用预览高亮缓存前，两轮最大帧间隔 41.734 / 19.889 ms；复用后两轮分别 4,113 / 4,115 帧，最大帧间隔 12.758 / 12.791 ms，均低于 18 ms。未测冷启动可交互时间。
- 主线复测 P95 / 最大值（ms）：帧间隔 6.421 / 12.791，UI 0.755 / 2.409，eframe CPU 6.124 / 12.588，追加间隔 54.708 / 60.589。压测工作集峰值 168.96 MiB；第 5 秒未见 WebView2Loader 或直接 WebView2 子进程。
- 无参数启动后空闲采样 15.30 秒（15 次，24 逻辑处理器）：整机口径 CPU 0.0043%，单核口径 0.1021%；工作集 160.97 MiB，未达到 <150 MB 目标。私有内存 85.19 MiB，不代替工作集。
- 用户提供的截图显示 200% DPI 下的中文编辑与混排预览。正式界面需改进工具栏留白、文字对比度和表格列宽。未独立复测微软拼音、托盘、二启、拖入和 125% / 150% DPI。
