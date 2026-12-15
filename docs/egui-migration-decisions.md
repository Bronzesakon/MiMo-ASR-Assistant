# egui 迁移决策备忘 · G1 已确认，G2 待人工验收

## Phase 2 原生工作区（2026-12-14）

- 已移除 `src-tauri/`。旧后端 38 个 Rust 文件中，19 个原样复用，17 个适配，入口和托盘由 `mimo`、`mimo-ui` 接管。`mimo-core` 统一处理窗口和 MCP 的任务队列。旧前端暂留作功能与测试对照，根工作区不依赖它。
- 2026-12-14 本轮 UI 完成后，本机 Windows GNU 锁定依赖验证：Core 224/224、UI 13/13；严格 Clippy `-D warnings` 与 Release 构建均通过。原生窗口通过辅助功能树确认标题和五个设置页；视觉截图、拉伸、DPI、真实密钥流程仍未验证。详见[验证范围](verification.md)。

## 已批准的新架构（2026-12-15；实现状态以验证记录为准）

- **优先级**：安全与高性能优先，其次是功能健壮性。
- **存储**：用户数据根目录保持 `%APPDATA%\com.mimo.asr.assistant`。新版使用 `settings.v2.dpapi`（整份设置文档使用 Windows DPAPI 加密）、`history.v2.dpapi`（DPAPI 加密）和 `prompts.v2.json`（原子写入）。新版不读取、解密或迁移旧 `config.json`（含 `ENC:` Key）、`business.v1.dpapi`、`history.v1.dpapi` 或 `prompts.json`；旧文件保留，不删除。
- **类型与外部接口**：Core/UI 内部使用强类型请求、状态和结果；MCP JSON-RPC 是兼容边界，现有外部工具名及参数保持不变，内部由适配层映射。详细工具契约见 [MCP 使用说明](mcp.md)。
- **流式 history**：为优先性能，保留稀疏持久化边界，不新增周期性 checkpoint。导入/关键操作、首次 `processing` → `transcribing` 转换及任务终态触发落盘；普通流式 delta 只累积在内存，不应触发全量 DPAPI 写盘；终态要求立即保存。2026-12-15 Windows CI run #36 的单元测试与构建已通过；50,000 字符长文本的运行时帧间隔、写入次数与延迟未做性能压测，仍待补充实测。
- **发布与验收**：Windows x64 `setup.exe` 由 CI 生成；2026-12-15 run #36 已生成并上传 artifact `tinggao-setup-rewrite-egui`（未发布正式 Release）。G2 尚未通过，需用户独立完成并确认真实密钥的导入、转写、规整和导出流程。
- 截至 2026-12-15，源码已采用 v2 设置/历史/提示词存储；Core/UI 队列、记录、设置、提示词与内部任务事件使用强类型，MCP JSON-RPC 保持在外部适配边界。普通流式 delta 不标记 history dirty；关键操作和终态触发保存，不新增周期性 checkpoint。2026-12-15 Windows MSVC CI run #36 已通过 check/test/Clippy/Release、RustSec 与 NSIS 安装器验收（Core 219/219、UI 14/14）。

## 听稿 UI 设计规范与实现状态（2026-12-14）

### 产品与文案

- 显示品牌为「听稿」；用户数据根目录保持 `%APPDATA%\com.mimo.asr.assistant`，存储文件名与格式按上方已批准架构更新，不读取或迁移旧文件。MCP 外部接口维持现有 JSON-RPC 工具名与参数；内部 Core/UI 强类型化属于目标，当前实现状态见[验证范围](verification.md)。
- 面向桌面音视频转写与文稿整理；主要路径为导入 → 转写 → 检查原文 → 按需规整 → 导出。语气简短、事实明确；动作放按钮，状态与错误不塞进按钮文案，不显示队列、revision、RPC 等内部术语。
- 颜色之外必须有文字状态；长路径放详情/提示，错误给出可理解原因；密钥只显示配置状态，不回显。

### 布局与交互规则

- 默认窗口 1200×800，最小 960×640；顶栏 48 pt、底栏 26 pt，侧栏宽度 240–280 pt，剩余宽度给正文；侧栏可拖动，文件行列表使用可见行绘制。
- 常规间距 4/8/12/16/24 pt；基础控件约 30 pt；设置目标宽 570 pt；圆角不超过 6 pt；正文 14 pt、辅助文字 12 pt。窄窗口以单栏/标签切换优先，宽窗口可并排对照；正文可独立滚动。
- 原文与规整稿分开复制、滚动和导出；结构化时间轴按需展开 chunk/sentence/word，缺失时间不自行补算。流式文本贴底；用户离开底部后停止追随，可手动回底。
- Markdown 仅解析本地字符串，当前实现不启用 HTML、图片获取或外链打开；纯文本可切换。内容块按估算高度虚拟化，窗口宽度变化会重新计算布局。
- 设置按转写、规整、提示词、MCP、通用分组。配置快照密钥字段在进入表单前清空，操作型配置命令只把 revision/theme 等必要结果送回界面；业务设置只提交相对基准变化字段，避免陈旧全表覆盖。

### 视觉 token

- Light/Dark 使用中性画布与面板、蓝色主操作、红色危险动作、绿/橙状态色；状态不可只靠颜色。
- `design.rs` 集中主题 palette、栏宽、控件高度、面板/文字色与间距；`components.rs` 提供主/次/危险按钮、字段、标题、状态与拖放区；不引入通用大组件库。
- Light/Dark 对比度与 960–3840 宽度侧栏布局单测已运行并通过；这不等价于真实屏幕色彩、缩放或 WCAG 完整验收。

### 验证边界

2026-12-14 的源码已通过本机 Windows GNU 锁定依赖测试、严格 Clippy 和 Release 构建；这些结果不覆盖 2026-12-15 后的存储与协议改动。提交 `c0ca483` 的 2026-12-15 Windows MSVC CI run #36 已通过自动测试、严格 Clippy、Release 构建与 NSIS 安装器验收并产出 `setup.exe` artifact；本机安装后以 PrintWindow 核对主窗口深色渲染与“设置”文字按钮，旧设置文件保留。设置页交互截图、resize/最大化、多显示器 DPI、拖放及任务交互、长文本帧时间、空闲工作集和 G2 真实密钥流程仍未验证，G2 尚未通过。详细状态见 [验证范围](verification.md)。本设计规范不等价于验收通过。


## G0 迁移盘点与设计决策（历史记录）

> 以下清单以迁移前本地 main `608b766` 加未提交的 Qwen/MCP 工作区为基准；命令清单、框架符号和行号只用于追溯旧代码，不描述当前文件结构。
>
> **已撤销的旧发布说明**：旧版 README 对 1.1.4 的“Releases 直接下载原始 EXE、不是 ZIP”描述及其 Release/tag 操作流程不再是本分支发布指引。本分支由 CI 生成 NSIS `setup.exe`；2026-12-15 run #36 已产出 artifact（未发布正式 Release）。现行目标与状态以上方“已批准的新架构”为准。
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
- **历史出包决定**：当时选择独立 NSIS `setup.exe`，计划由 CI 打包原生 EXE 与资源并在隔离目录静默安装验收；当前已由 2026-12-15 run #36 产出 artifact 且未发布，目标与状态见上方已批准架构。
- **已撤销的旧数据兼容建议**：迁移初期曾建议沿用旧 DPAPI 历史和旧配置迁移。新架构已明确不读取或迁移 `config.json` / `ENC:`、`business.v1.dpapi`、`history.v1.dpapi`、`prompts.json`；旧文件保留不删除。MCP 功能仍保留，但其 JSON-RPC 外部工具名和参数不变。
- `gh release list` 和 `git ls-remote` 确认正式版标签为 [1.1.4](https://github.com/Bronzesakon/MiMo-ASR-Assistant/releases/tag/1.1.4)（无 v，引用 12eb3bf）。仅使用该版安装包做资源对照，不以 latest 替代。
- G0 已获确认，从 main 切出 rewrite/egui。本次迁移允许用 E 盘 Rust 工具链本地编译运行，同时推送分支执行 CI。未授权合并或发布。
- 2026-12-14 用户确认 G1 通过，指出原型界面简陋。该确认仅允许进入 Phase 2，不代表外观或内存达标。G2 须独立确认：工作区无 Tauri、全量测试通过，真实密钥完成导入、转写、规整、导出。

## Phase 1 实测（2026-12-14）
- `4f3d925` 的 [Windows CI](https://github.com/Bronzesakon/MiMo-ASR-Assistant/actions/runs/49195025965) 通过：依赖及 Markdown 特性检查、测试、Clippy `-D warnings`、Release 构建、原型上传。本机测试 4/4 通过。
- 本机 Release 运行 `spike/egui/verify.ps1`：预热后追加 500 个完整 Markdown 块，每块 100 汉字，目标间隔 50 ms。两轮均为 50,000 汉字、25.001 秒，最多同时渲染 4 块。未覆盖任意位置断开的 Markdown 片段。
- 复用预览高亮缓存前，两轮最大帧间隔 41.734 / 19.889 ms；复用后两轮分别 4,113 / 4,115 帧，最大帧间隔 12.758 / 12.791 ms，均低于 18 ms。未测冷启动可交互时间。
- 主线复测 P95 / 最大值（ms）：帧间隔 6.421 / 12.791，UI 0.755 / 2.409，eframe CPU 6.124 / 12.588，追加间隔 54.708 / 60.589。压测工作集峰值 168.96 MiB；第 5 秒未见 WebView2Loader 或直接 WebView2 子进程。
- 无参数启动后空闲采样 15.30 秒（15 次，24 逻辑处理器）：整机口径 CPU 0.0043%，单核口径 0.1021%；工作集 160.97 MiB，未达到 <150 MB 目标。私有内存 85.19 MiB，不代替工作集。
- 用户提供的截图显示 200% DPI 下的中文编辑与混排预览。正式界面需改进工具栏留白、文字对比度和表格列宽。未独立复测微软拼音、托盘、二启、拖入和 125% / 150% DPI。
