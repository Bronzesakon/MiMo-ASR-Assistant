# 验证范围

2026-12-16，Windows x64，听稿（TingGao，由 `rewrite/egui` 切换而来的主线）。G1 已确认，G2 尚未通过，仍待窗口内人工验收。下列结果按验证对象区分。

## TingGao 改名与故障修复验证（2026-12-16，Windows MSVC CI run #47）

- 提交 `d9e53a5` 的 [Windows CI run #47](https://github.com/Bronzesakon/TingGao/actions/runs/49811337203) 通过。`rust` job 完成 ffmpeg SHA-256、原生依赖边界、Core 测试清单门槛、`cargo check --workspace --locked`、`cargo test --workspace --locked`（Core 224/224、UI 18/18）、严格 Clippy 与 Release 构建；`security` job 通过 RustSec 审计；`package` job 用 NSIS 生成安装包并在隔离目录完成静默安装/启动/短音频转码/卸载/数据目录哨兵验收，上传 artifact `tinggao-setup-rewrite-egui`（4,268,472 字节，内含 `tinggao-setup.exe` 4,281,439 字节，SHA-256 `982ef60a9fcedcc9e2c758942873ce70890473cd7f06dbc0b8b38c1e38616aa1`）；`release` job 因手动触发分支按条件跳过，未发布正式 Release。
- 改名：工作区包为 `tinggao-core`/`tinggao-ui`/`tinggao`，主程序 `tinggao.exe`，安装器 `tinggao-setup.exe`；MCP `serverInfo.name=TingGao`、命名管道 `tinggao-mcp-v1-{sid}`；用户数据根 `%APPDATA%\com.tinggao.assistant`；日志文件名前缀 `tinggao_`、临时目录根 `%TEMP%\tinggao`、元数据 `.tinggao_meta.json`；环境变量 `TINGGAO_FFMPEG_REQUIRE` 与资源清单 `resources/tinggao.manifest`；旧 Tauri/Vue 源码、npm 配置与旧工作流已从主线移除，旧 main 存档在 `archive/tauri-vue`（`770ea62`）。服务商名称 `MiMo` 及其模型 ID 保留。
- 修复：左侧文件卡片操作区改用 `shrink_clip_rect` 与父裁剪求交，并为搜索栏/底部设置栏绘制不透明底色，新增 `card_action_buttons_stay_clipped_to_scroll_viewport` 回归测试；MCP `submit` 入队前探测文件大小与时长并写入任务摘要，新增 `admitted_duration_is_visible_before_flash_completion` 测试；历史记录中缺失时长的非完成项在启动后后台探测并回填，新增 `missing_duration_backfill_only_targets_records_without_result_or_duration` 测试；Qwen 失败分类可识别内容审核错误码并将非 200 状态携带的限流/服务异常错误码归入可重试，携带 `language_hints` 的分片遇 HTTP 400 时自动去掉提示按自动识别重试一次；失败文案由“不可重试/可重试”改为“请重新转写/临时故障”；对已终态任务的取消请求改为幂等返回当前摘要；服务商非成功 HTTP 响应会有限读取正文并提取脱敏后的 `code`/`message`/`request_id`（替换 API Key、压缩控制字符与长度），随 HTTP 状态码写入日志与任务错误详情，左侧卡片显示最多 3 行错误并提供悬停全文，相关脱敏测试 `status_error_keeps_sanitized_provider_detail_and_redacts_secret` 覆盖；兼容 `data:{...}` 形式的 SSE 错误 JSON，并把 Qwen 对静音/无语音分片返回的 `ASR_RESPONSE_HAVE_NO_WORDS` 视为空分片继续后续时间轴，不再使整份音频失败。
- 本机 Windows GNU 锁定依赖验证：上述修复后 `cargo test --workspace --offline --locked --target x86_64-pc-windows-gnu` 通过（Core 226/226、UI 18/18），`cargo clippy --workspace --offline --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings` 通过。

## 前序验证结果（2026-12-16，Windows MSVC CI run #46）

- 提交 `e832bb4` 的 [Windows CI run #46](https://github.com/Bronzesakon/TingGao/actions/runs/49798626962) 通过。`rust` job 完成 ffmpeg SHA-256 校验、原生依赖边界检查（无 Tauri/WebView2，Markdown 无 `fetch`/`embedded_image`）、Core 测试清单门槛（至少 217，实际 224）、`cargo check --workspace --locked`、`cargo test --workspace --locked`（Core 224/224、UI 17/17）、`cargo clippy --workspace --locked --all-targets -- -D warnings` 和 Release 构建。
- `security` job 的 RustSec 审计通过：`.cargo/audit.toml` 仅忽略 3 条 Linux AT-SPI/DBus unmaintained 公告，CI 先确认这些 crate 不在 Windows MSVC 解析图中，再以固定版 `cargo-audit 0.22.2` 执行 `cargo audit --target-arch x86_64 --target-os windows --deny warnings` 并通过。
- `package` job 通过：NSIS 3.13.0 构建 `setup.exe`，在隔离目录静默安装并验证安装目录、程序/ffmpeg 文件与 ffmpeg SHA-256、图标/ProductName、开始菜单两个快捷方式与两个 HKCU 注册表项、安装的 ffmpeg 短音频转码、程序启动存活；随后静默卸载并确认安装目录、快捷方式与注册表项清理，以及真实 Known Folder `%APPDATA%\com.tinggao.assistant` 中的哨兵文件保留。该 job 上传 artifact `tinggao-setup-rewrite-egui`（zip 4,261,795 字节，内含 `tinggao-setup.exe` 4,274,746 字节，30 天保留，当前未过期）；`release` job 因手动触发 `rewrite/egui` 按条件跳过，未发布正式 Release。
- 源码已切换到 `%APPDATA%\com.tinggao.assistant` 下的 `settings.v2.dpapi`、`history.v2.dpapi` 与 `prompts.v2.json`；旧 `config.json`（含 `ENC:` Key）、`business.v1.dpapi`、`history.v1.dpapi`、`prompts.json` 不读取、不迁移、不删除；旧路径源码引用仅用于隔离测试。
- Core 队列与历史使用 `Command`、`Receipt`、`TaskRecord`、`TaskSummary`、`TaskDetail` 等 Rust 类型；UI 队列、记录详情、偏好设置和提示词边界也已切换到强类型 API。MCP JSON-RPC 是外部边界，工具在适配层映射到 Core 类型；2026-12-16 起移除 `wait` 工具，`task` 新增 `status` 动作返回 `TaskSummary` 轻量摘要（不含正文/分片），终态后用 `records`/`export` 取详情；`capabilities.current` 返回当前生效的 `provider`/`model`/`polish`，静态 `providers`/`qwen`/`mimo` 保持目录语义；同时移除工作区/默认输出目录与 SSE 配置字段，`submit` 每次必填 `paths` 与 `output_dir`，应用侧不再做工作区与路径安全校验（由 agent 权限管理负责）；`polish` 不传 `prompt_id` 使用当前选中提示词，显式 `prompt_id` 仅对本次任务生效（`polish_prompt_content` 回归测试），不改变选中项；设置 patch 在进入仓库事务前解析为类型。
- Qwen 与 MCP 旧配置清理：`QwenOptions`、`BusinessSettingsPatch`、设置存储读写、设置页、MCP Schema 与工具校验移除 `region` / `workspace_id` / `base_url` / `sse`，以及业务设置中的 `workspace` / `output_dir`；官方转写与兼容规整地址固定为常量，SSE 请求头固定启用。当前 v2 设置解码时清洗这些历史字段，测试覆盖旧字段拒绝、不再序列化、未来 schema 只读保留及保存兼容；MCP 每次调用直接传入输入路径与输出目录，移除应用侧盘符、穿越/设备名/ADS、链接/重解析点、硬链接与媒体头校验（由 agent 权限管理负责），保留输入存在性检查、输出目录创建与导出重名自动改名。
- 历史 schema 为 2。损坏或不支持的版本拒绝覆盖；普通流式 delta 不触发全量 DPAPI 写盘，终态与关键操作保存，不新增周期性 checkpoint。此项为代码检视与单测覆盖说明，未做 50,000 字符长文本运行时性能测量。
- 服务商非成功 HTTP 响应的正文被丢弃，仅保留状态码与安全说明；回归测试确认响应正文不进入错误 Display/Debug、重试日志或 UI 任务记录。
- 2026-12-16 本机 Windows GNU 锁定依赖验证：`cargo test --workspace --offline --locked --target x86_64-pc-windows-gnu` 通过（Core 224/224、UI 17/17，覆盖按任务语种提示、全局语种字段移除、MCP 显式规整提示词单次生效、MCP 移除 `wait`、`task status` 轻量摘要与 `capabilities.current` 当前配置字段、MCP 无工作区/移除应用侧路径校验、直接输出目录、旧字段清洗与 SSE 固定测试）；`cargo clippy --workspace --all-targets -- -D warnings` 通过。
- 2026-12-15 本机 Windows GNU 锁定依赖（`x86_64-pc-windows-gnu`）验证：`cargo check --workspace --all-targets` 无 warning；`cargo test --workspace` 通过（Core 224/224、UI 16/16，含新增 Qwen 清理测试与文件卡片布局渲染测试）；`cargo clippy --workspace --all-targets -- -D warnings` 通过。
- 2026-12-15 原生 UI 重建验证：本机构建 debug EXE 后以 PrintWindow 截图与 Windows UI Automation 核对：Windows 原生标题栏保留；左侧栏固定 280px、分隔线不可拖动、设置按钮固定在侧栏底部；点击后右侧工作区平铺显示设置页（52px 标题栏与关闭按钮，主题/转文字/规整/提示词/MCP/日志连续分区，无弹窗遮罩），关闭返回工作区；亮/暗主题切换后标题栏与工具栏/侧栏/工作区背景像素一致（暗色 32,32,32；亮色 243,243,243）；Qwen 设置只展示固定官方地址提示，不再出现地域/Workspace/Base URL 字段。本地测试结束后主题已恢复“跟随系统”。后续按用户反馈修复：设置页移除 680px 最大宽度，字段/下拉框/输入框/按钮与页脚左右两侧对齐并铺满右侧工作区；提高暗/亮主题控件填充、边框（暗色 `#3c3c3a`、亮色 `#c4c4c2`）与次级文字对比度，聚焦边框使用强调色；撤销设置页“启用 SSE”复选框，SSE 固定启用并在保存时纠正旧配置为开启；补充说话人分段、热词表 ID 与上下文示例说明。已用 PrintWindow 复核全宽/边框效果。
- 2026-12-16 本机静默安装 run #43 的 `setup.exe`（`/S`，退出码 0）：安装程序替换 `tinggao.exe`（SHA-256 `8B107CE118ABE6D5248AC7255F7273FFE005194A9120455AB92405A3FFB36598`，9,521,152 字节；安装包 SHA-256 `3fcc7f5229f2c5a3d80a511782506f609e06873d1cce561c500e7930146b2443`）；安装前后当前 `settings.v2.dpapi` 哈希未变（`EF8BE1F53EEAB82F7DD301DD98CEB70FBF5C14B8AC0813BDFF54DAD2360E90E9`）。启动已安装程序后用 UIA 打开设置核对：全局“语种提示”字段已移除，Qwen 区域保留“保存密钥”按钮并显示新的按文件提示；MCP 区域显示“文件访问权限由调用方（agent）管理”提示，不再出现“工作区目录”“默认输出目录”“启用 SSE”等字段/选项；Qwen 固定地址提示、内置默认提示词“默认提示词”与全宽平铺设置页正常。另用临时历史记录验证点击文件“转写”会弹出“指定语种提示”模态框，包含自动识别、最多 4 个语种复选框（如中文 zh/英语 en）、开始转写、取消；测试后已结束进程并恢复原历史文件与设置。
- 2026-12-16 本机静默安装 run #44 的 `setup.exe`（`/S`，退出码 0）：安装程序替换 `tinggao.exe`（SHA-256 `80EDF740E269DC78CF5F35BFE57C226EFECDFDC375B6635AFFA1DE868DFEDC42`，9,506,304 字节；安装包 SHA-256 `7bd9d44a4232c009452455124cf0cbe818ff431f68328dd204ac65e1a270dd36`）；安装前后当前 `settings.v2.dpapi` 哈希未变（`EF8BE1F53EEAB82F7DD301DD98CEB70FBF5C14B8AC0813BDFF54DAD2360E90E9`）。run #44 仅变更 MCP 规整提示词选择逻辑（新增 `polish_prompt_content` 单测），界面与设置页沿用上方 run #43 的 UIA 核对，没有 UI 变更。
- 2026-12-16 本机静默安装 run #45 的 `setup.exe`（`/S`，退出码 0）：安装包 SHA-256 `b686f86c43973e430c6c08d536a575dfa4df4fd72e3263efd13263da0318464f`（4,283,019 字节），安装程序替换 `tinggao.exe`（SHA-256 `547bb2852a9a3f248b68ee0042e5585180177b06a7bc77d87b092fd949d32d98`，9,539,072 字节）；安装前后当前 `settings.v2.dpapi` 哈希未变（`EF8BE1F53EEAB82F7DD301DD98CEB70FBF5C14B8AC0813BDFF54DAD2360E90E9`），测试前 `history.v2.dpapi` 为 `3d8bb074b9ee8377b24533e9b36242caf1f3fb2c9124347fc7a0701bea9eb7e2`。用临时 DPAPI 历史记录与 UIA 临时开启内置 MCP 后，通过已安装程序 `--mcp` 执行真实 JSON-RPC 会话：`tools/list` 返回 13 个工具且不含 `wait`，`task.inputSchema.action` 为 `status,pause,resume,cancel,retry`，直接调用 `wait` 返回 `-32602`；`task status` 返回轻量摘要（`status=completed`、`progress=100`、`polishStage=completed`、`duration_ms=2500`、`model=qwen-audio-3.1-asr-flash`，字段不包含 `text`/`polished_text`/`chunks`/`parameters`/`speakers`/`outputDir`，临时正文标记不出现），同一记录经 `records` 返回完整正文；不存在的任务 ID 状态查询返回“任务不存在”。测试进程退出码 0、stderr 为空；测试后停止应用并恢复原 `settings.v2.dpapi` 与 `history.v2.dpapi`（哈希回到测试前值）。该测试未发起真实转写请求，G2 仍未验收。
- 2026-12-16 本机静默安装 run #46 的 `setup.exe`（`/S`，退出码 0）：安装包 SHA-256 `12f2436bdd404deb978846e9f2517cf7a06fc1f4924171b516ba736a16f72a51`（4,274,746 字节），安装程序替换 `tinggao.exe`（SHA-256 `df75b4e5dc9c62547eeb464dc4f31aa1ff59b3fb9851ef8d064e0932dd7509ee`，9,512,448 字节）；安装前后当前 `settings.v2.dpapi` 哈希未变（`9808bd90b4c864faf6484e5fe6ae46296c3942843b12d0fd2f6c99eb3009af2b`），测试前 `history.v2.dpapi` 为 `184f177d2cc5ee982cf95aafa7413a66803819ab7eb62d72b33bbc2b22edf756`。启动已安装程序后通过真实 `--mcp` 会话调用 `capabilities`/`settings`：`capabilities` 顶层含 `current,mimo,providers,queue,qwen`，`current.provider=qwen`、`current.model=qwen-audio-3.1-asr-flash`、`current.polish={provider:bailian,model:qwen3.8-flash}`，与 `settings` 的 `provider`/`model`/`polish` 完全一致；静态 `qwen.model` 与 `mimo.model` 仍分别保留。MCP 进程退出码 0、stderr 为空。测试后停止应用并恢复原 `settings.v2.dpapi` 与 `history.v2.dpapi`（哈希均回到测试前值），再以恢复后的设置重启应用复测一次，结果一致；应用当前保持运行。
- 真实窗口 GUI 全链路（拖放/导入→转写→规整→导出）、窗口拉伸/最大化、多 DPI、真实服务商 Key 的 G2 仍未验证，G2 待用户独立确认。CI 不运行真实 API 请求。

## 本轮原生 UI 与构建验证（2026-12-14，历史记录）

- 已落代码：听稿品牌、egui 设计 token、可搜索文件列表、工作区状态操作、原文/规整稿/时间轴视图、提示词与五类设置。Markdown 只解析本地文本；图片显示屏蔽占位，HTML 作为普通文本显示，不取外链或加载图片。
- Windows GNU 锁定依赖离线验证：`cargo check -p tinggao-ui --offline --locked --target x86_64-pc-windows-gnu` 通过且 0 warning；`cargo test --workspace --offline --locked --target x86_64-pc-windows-gnu` 通过，Core 224/224、UI 13/13；`cargo clippy --workspace --all-targets --offline --locked --target x86_64-pc-windows-gnu -- -D warnings` 通过；`cargo build --workspace --release --offline --locked --target x86_64-pc-windows-gnu` 通过。
- Release EXE：`target/x86_64-pc-windows-gnu/release/tinggao.exe`，10,060,800 字节。旧 `target/G2/tinggao.exe` 保持 8,734,720 字节，未覆盖；两者哈希以本节下次更新时的实测为准。
- 已启动新 Release EXE。辅助功能树确认原生窗口标题“听稿”、空态导入入口、转写/规整/提示词/MCP/通用设置页可打开；设置中密钥只呈现配置状态，本次未输入或保存密钥。窗口截图接口返回“hidden or unrendered”，因此配色、排版和图标视觉效果未能截图核验。
- 2026-12-14 当时尚未实测：真实文件选择与拖放、转写/规整/导出完整 GUI 链路、窗口拉伸、多显示器 DPI、托盘恢复、长文本帧时间、空闲 CPU/内存、AccessKit 屏幕阅读器体验以及 MSVC runner 上的 CI 结果。当时本机 `cargo audit 0.22.2 --deny warnings` 加载 1,644 条公告并扫描 468 个锁定依赖，以退出码 1 结束：发现 `chrono 0.4.46`、`zbus_names 4.3.5`、`zvariant 5.15.1`、`zvariant_derive 5.15.1` 四条 unmaintained 公告，同时 crates.io 撤回状态检查多次超时；**该旧审计结论已撤销**，2026-12-16 Windows CI run #46 已按 Windows 目标通过 RustSec，见上方。
- 2026-12-14 当时 `.github/workflows/ci.yml` 已改为原生 workspace 检查、RustSec 审计和 CI NSIS `setup.exe` 安装器，package job 等待 Rust 检查与安全审计通过；当时尚未推送或在 GitHub runner 上执行、`setup.exe` 尚未生成或发布（**该状态已撤销**：2026-12-16 run #46 已通过并产出、上传 `setup.exe` artifact，未发布 Release）。G2 尚未通过，仍需用户独立确认；真实服务商 Key 流程不以本地单测或代码存在替代。

## 前序迁移验证（历史记录）

以下记录来自 2026-12-14 本轮 UI 改动之前的迁移阶段；当前测试计数与窗口状态以本节上方为准。

- [59c8f7c 的 Windows CI](https://github.com/Bronzesakon/TingGao/actions/runs/49226074307) 通过。MSVC 与本机 GNU 均通过工作区测试 223/223、全目标 Clippy `-D warnings` 和 Release 构建。旧后端 217 个测试名均出现在新编译清单中。其余 6 项覆盖 Roaming 路径、共用目录导出、8.3 短名、队列、事件和历史恢复。
- 移除 `src-tauri/` 后，本机 GNU 用锁定依赖离线复跑工作区测试 223/223、全目标严格 Clippy 和 Release，均通过。验收 EXE 与构建结果的 SHA-256 同为 `7f0a322b3774d5f77f56891864f5713138a3f37da32e74440e26e1bd2b7a1d18`。上面的 CI 链接对应移除前的提交。
- Windows GNU 依赖图含 3 个工作区成员、243 个包。未匹配到 Tauri、Wry、Tao 或 WebView2。`cargo tree -i tauri` 报未匹配到包。Windows CI 另查解析后的依赖和 Markdown 特性。
- 首轮 MSVC 测试有两项输入校验失败。本机用同一目录的长名和短名复现，修正后两种路径各通过原有 6 项输出测试。新增短名与硬链接回归也已通过。工作区逐层固定目录句柄，以父目录和文件的最终路径核对名称。
- 本机 `target/G2/tinggao.exe` 为 GNU Release，8,734,720 字节。配套 `resources/ffmpeg.exe` 的 SHA-256 为 `563b70c1ddd42bcddf3b5edabacec2fdd0edb61d81175b2816a922135723ba47`。未制作安装包。

## 历史验证：旧存储、真实账号与窗口（2026-12-14；不代表批准的新架构）

以下结果是在新存储决策获批前，针对旧代码及隔离副本进行的历史验证；它不表示新版会读取或迁移这些旧文件。

- 用旧安装版 `config.json`、`prompts.json` 的隔离副本验证 DPAPI 解密、服务商和模型选择、提示词数量及选中项。旧日志目录不存在，未做日志副本迁移。临时副本和合成录音均已清理。
- 用 12.65 秒合成中文录音验证捆绑 ffmpeg 转为 16 kHz 单声道 16-bit WAV。通过核心队列导入，使用 MiMo 转写和旧配置选中的规整模型。转写 42 字符，规整 46 字符，两者均命中 4 个预设关键词。TXT 回读及加密历史与规整稿一致。该次检查共耗时 7.83 秒，含本地处理和网络请求。测试使用预设保存路径，未操作窗口内文件对话框。密钥用于服务商 HTTPS 鉴权，未在测试输出中回显。
- 修复版主窗口启动并响应，启动前后配置与提示词哈希相同。第二个进程退出码 0，首个进程仍响应，主程序只剩 1 个。一次采样未见 WebView2 模块或直接子进程。桌面工具只能读取标题栏，无法取得业务区截图，窗口内导入、转写、规整、导出待人工确认。
- `--mcp` 离线时返回 `-32001`。桌面应用运行且 MCP 默认关闭时，UTF-8 读取 `initialize` 返回原请求 ID 和 `-32003`。未验证启用后多客户端并发、自动导出、审计及托盘恢复。

## 其他边界

- [Flash 能力矩阵](qwen-flash.md) 依据官方资料。百炼 ASR 与 Qwen3.8 Flash 真实账号、双人中文会议、长音频、方言和热词、暂停恢复、同步与 SSE 对照、质量和费用均未验证。官方未提供原生润色独立开关，说话人编号仅按片解释。
- 迁移前工作区通过前端类型检查、ESLint 和 Vitest 8 文件 56 项。旧前端尚待后续阶段清理。新窗口正式外观、DPI、性能、安装与发布仍待验收。
