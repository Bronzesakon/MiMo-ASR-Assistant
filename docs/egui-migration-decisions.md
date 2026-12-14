# egui 迁移决策备忘 · G1 已确认，G2 待人工验收

## Phase 2 原生工作区（2026-12-14）

- 已移除 `src-tauri/`。旧后端 38 个 Rust 文件中，19 个原样复用，17 个适配，入口和托盘由 `mimo`、`mimo-ui` 接管。`mimo-core` 统一处理窗口和 MCP 的任务队列。旧前端暂留作功能与测试对照，根工作区不依赖它。
- 移除后本机 GNU 复测 223/223，严格 Clippy 与 Release 均通过。真实 MiMo 核心链路已通过，窗口内操作待验收。详见[验证范围](verification.md)。

## 迁移前基线

G0 盘点基准：本地 main `608b766` 加未提交的 Qwen/MCP 工作区。命令清单与行号均指迁移前的基准。
目标：唯一 Rust workspace；mimo-core 持有业务，mimo-ui 使用 egui，mimo 负责启动。无浏览器、Node、Tauri 或双构建路径。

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
- 选独立 NSIS：延续现有 Windows 安装形态、静默安装与隔离验证；CI 复核无 WebView2Loader、无浏览器子进程及 ffmpeg 哈希。保留限制外链、禁 HTML 与图片外取。
- 旧项目文档仅覆盖 MiMo；建议保留工作区 Qwen ASR、百炼 qwen3.8-flash 规整、MCP 与 DPAPI 历史。旧 WebView2 存在性检查需反转，npm 测试需等价迁移。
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
