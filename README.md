# 听稿（TingGao）

> 听稿（英文名 TingGao）是纯 Rust + egui 的 Windows x64 原生桌面应用，当前主线由原 `rewrite/egui` 切换而来。G1 已通过，G2 尚未通过，仍待用户在窗口内独立验收。用户数据根目录为 `%APPDATA%\com.tinggao.assistant`，MCP 服务名为 `TingGao`；MCP 已移除工作区与默认输出目录配置，每次调用直接传入路径和输出目录；新版不读取或迁移旧版配置、Key、历史或提示词文件。v2 存储实现与逐项验证状态详见[迁移记录](docs/egui-migration-decisions.md)与[验证范围](docs/verification.md)。
>
> 2026-12-17 Windows x64 MSVC CI（run #62，提交 `6288c42`）通过：RustSec、工作区检查/测试（Core 253/253、UI 36/36）、严格 Clippy `-D warnings`、Release 构建、NSIS 安装验收，并更新 `latest` 预发布（未发布正式 Release）。artifact `tinggao-setup-main` zip 4,293,989 字节；`latest` 预发布 `tinggao-setup.exe` 4,306,948 字节，SHA-256 `07a369c9903482953bd8a5713f7975ea4459e87ea7f4f06a192d1bbff944fe62`。本次修复：Markdown 滚动视口坐标错位导致的空白、流式重建高度缓存抖动与高度估算、中文/标点紧邻的 `**...**` 解析、实际粗体字体渲染；自动沉底改为精确滚动到底部并进入粘底、流式规整稿跟随、静态历史从顶部打开、保留 60/8 滞回；全局滚轮 40→120px（左侧文件栏单独保持 40px 原速）；规整失败显示脱敏具体错误原因，默认提示词禁止摘要/提纲/附加“注：…”并在未修改时备份迁移，PartialStream 记录脱敏底层原因；MCP `records(id)` 去除重复封装并默认省略逐词时间轴（实测 406KB 对比原 5.9MB），`export` 支持 `md`/`polished_txt` 规整稿导出且自动改名不覆盖，自动导出仍仅原文 TXT。已静默安装 run #62 包并实测历史/设置保留、提示词备份迁移、MCP 端到端及安装版首屏加粗渲染；锁屏环境无法注入真实滚轮，实际滚轮手感、live 流式与 WorkBuddy 客户端 `-32603` 复测需窗口内确认；真实 Key 的 G2 仍未验收。
>
> 2026-12-17 Windows x64 MSVC CI（run #60，提交 `6cf2413`）通过：RustSec、工作区检查/测试（Core 242/242、UI 23/23）、严格 Clippy `-D warnings`、Release 构建、NSIS 静默安装/启动/转码/卸载验收，并更新 `latest` 预发布（未发布正式 Release）。artifact `tinggao-setup-main` 内含 `tinggao-setup.exe` 4,290,810 字节，SHA-256 `e10592a946595faaff1dbd78f228b6824f4a73cea20bab705159a8f6efe8a3f8`。本次修复：HTTP 429（如 `Throttling.RateQuota`）默认不限制尝试次数自动重试（优先 `Retry-After`，否则 2→4→8→16→32→60 秒退避封顶 60s 并加 0~500ms 抖动，不占用普通错误 3 次尝试预算，退避/RPM 等待响应取消与转写暂停；额度/欠费类不可恢复错误不重试）；修复规整 `Base URL 不能为空`（内置百炼固定官方兼容地址 `https://maas.qianwenaiapi.com/compatible-mode/v1`，UI 与 MCP 共用队列路径）；已完成转写切换文件后不再显示空白（最近详情缓存、刷新代际失效、加载中提示）；设置页显示自动探测的当前安装路径与可复制的 `TingGao` stdio 配置示例；MCP 转写自动导出与 `export` 仅生成原文 TXT（不再生成 JSON/meta）。已静默安装 run #60 包并实测历史保留、仅原文导出、文件切换显示与设置页；12 并发日志分析显示稳定无重试约 4 并发、5 并发已边缘，建议把 Qwen 并发调低至 4–5；真实服务商请求的 G2 仍未验收。
>
> 2026-12-17 Windows x64 MSVC CI（run #57，提交 `7a1b81d`）通过：RustSec、工作区检查/测试（Core 230/230、UI 18/18）、严格 Clippy `-D warnings`、Release 构建、NSIS 静默安装/启动/转码/卸载验收，并更新 `latest` 预发布（未发布正式 Release）。artifact `tinggao-setup-main`（4,278,894 字节）内含 `tinggao-setup.exe`（4,291,860 字节，SHA-256 `08fc26ce925a7efd8f1e7fc242b90ce2899ef78a48578dd34b608a8734c8a845`）。本次将转写并发与 RPM 拆分为 MiMo 与 Qwen Flash 各自独立配置（MiMo 默认 8 并发/90 RPM；Qwen 默认 16 并发/540 RPM，可调 1–32 并发、1–540 RPM），两个模型各持独立限流器与独立 60 秒 RPM 滑动窗口，互不占用额度；当前只按并发与 RPM 限流、不按 TPM 记账（Qwen 官方 ASR 限流表北京/新加坡 600 RPM、未列 TPM；MiMo 规范 100 RPM/10K TPM）。旧 v2 共享配置加载时兼容迁移（旧默认 8/90 → MiMo 8/90 + Qwen 16/540，自定义值保留），设置页与 MCP `configure`/`settings`/`capabilities` 已同步拆分字段。已静默安装 run #57 包，并通过已安装程序 `--mcp` 实测迁移、独立修改与持久化、切换模型时队列并发各自生效，以及 UI 文案/值/排版；12 条历史记录与提示词保留，真实服务商请求的 G2 仍未验收。
>
> 2026-12-16 Windows x64 MSVC CI（run #47，提交 `d9e53a5`）通过：ffmpeg SHA-256、原生依赖边界、Core 224/224 与 UI 18/18 测试、严格 Clippy `-D warnings`、Release 构建、定向 RustSec 审计，以及 NSIS 静默安装/启动/ffmpeg 安装态哈希与短音频转码/静默卸载/用户数据哨兵保留验收。已上传 `setup.exe` artifact `tinggao-setup-rewrite-egui`（zip 4,268,472 字节，内含 `tinggao-setup.exe` 4,281,439 字节，未过期），未发布正式 Release。本次同时完成 TingGao/tinggao 全量改名（工作区 crate、可执行文件、安装器、MCP 服务名与管道、数据目录与日志/临时目录前缀；旧 Tauri/Vue 源码仅保留在 `archive/tauri-vue` 存档分支），并修复左侧文件队列上下区域裁剪溢出/透底、MCP 提交未记录文件大小与时长导致显示 `--:--`、Qwen 400 错误分类与带语种提示分片自动降级重试、失败文案与取消竞态；历史记录中缺失时长的任务会在启动后后台探测回填；服务商 HTTP 错误的脱敏状态码、错误码、消息与请求 ID 会写入日志并显示在左侧任务卡片错误详情中（最多 3 行，悬停可看全文）；Qwen 对静音/无语音分片返回的 `ASR_RESPONSE_HAVE_NO_WORDS` 按空分片跳过并继续后续分片，不再中断整份音频；转写并发与 RPM 已拆分为 MiMo 与 Qwen Flash 各自独立配置（MiMo 默认 8 并发、90 RPM；Qwen 默认 16 并发、上限 32 并发、RPM 上限 540），两个模型各持独立限流器与 60 秒 RPM 滑动窗口，互不占用额度，当前仅按并发与 RPM 限流、不按 TPM 记账；设置页与 MCP `configure`/`settings`/`capabilities` 已同步拆分字段，旧 v2 共享配置加载时兼容迁移。原生 UI 已按旧 Tauri 样式重建：左侧固定 280px 不可拖动侧栏、底部设置按钮、设置页在右侧工作区平铺（全宽对齐、增强控件边框对比度）、Qwen 下拉不显示模型 ID、内置默认提示词显示为“默认提示词”、原生 Windows 标题栏与系统窗口背景同步（暗色 `#202020` / 亮色 `#F3F3F3`）。语种提示已改为点击文件“转写”时在弹窗按任务选择（最多 4 个，随任务保存），不再作为全局设置；MCP 已移除工作区/默认输出目录与 SSE 配置字段，每次调用由 agent 直接传入输入路径与输出目录，应用侧路径安全校验由 agent 权限管理替代，SSE 固定启用；切换转写服务商即自动保存，百炼 Key 提供“保存密钥”；MCP `polish` 显式 `prompt_id` 仅单次生效，不改变当前选中提示词；MCP 已移除 `wait` 工具，改为 `task` 的 `status` 动作返回轻量状态摘要，终态后用 `records` 取全文或 `export` 导出；`capabilities.current` 返回当前生效的 `provider`/`model`/`polish`，`providers`/`qwen`/`mimo` 仅表示静态支持能力。详见 [MCP 使用说明](docs/mcp.md)。已用 PrintWindow/UI Automation 核对主窗口、平铺设置页、语种选择弹窗并静默安装 CI 包，并通过已安装程序 `--mcp` 实测工具目录、`wait` 已移除、`task status` 轻量摘要及 `capabilities.current` 与 `settings` 一致性；完整窗口交互（导入转写流程、拖放、拉伸、多 DPI）、长文本性能与真实 Key 的 G2 仍未验证；下文“正式版 1.1.4 功能对照”只描述旧版，不代表原生分支的端到端验收。

本地音频转文字工具，支持 AI 规整、多文件并发处理。

默认转写保留 MiMo，另可选择[千问AI平台（百炼）Flash 3.1](docs/qwen-flash.md)。新配置默认用 [Qwen3.8 Flash 规整](docs/polish-models.md)。在设置中填写一套平台 API Key 即可：官方地址固定，无需填写地域、Workspace 或 Base URL，API Key 决定所属业务空间；两种调用需要分别有权限。

可选的[内置 MCP](docs/mcp.md) 默认关闭。队列与历史共用，任务记录在本机以 Windows DPAPI 加密保存；导出文件为明文，请妥善保管。见[验证范围](docs/verification.md)。

## 原生窗口验收

当前原生界面已实现固定 280px 左侧文件栏（底部设置入口）、右侧工作区与全宽平铺设置页切换（主题/转文字/规整/提示词/MCP/日志）、按状态展示操作的文件卡片、原文/规整稿双栏与 Markdown 样式、复制与导出、提示词管理、主题切换及系统窗口色同步。2026-12-16 Windows MSVC CI run #46 的自动测试、严格 Clippy、Release 构建与安装器验收已通过（见上文）；已用 PrintWindow 与 UI Automation 核对主窗口、底部设置按钮、平铺设置页关闭/打开及亮暗主题背景同步，并静默安装 run #46 的 CI 包后复测；设置页已移除全局“语种提示”字段并确认点击“转写”弹出按文件语种选择框；MCP 设置区不再出现工作区目录、默认输出目录与 SSE 选项；通过已安装程序的 `--mcp` 实测 `wait` 已移除、`task status` 仅返回轻量摘要而 `records` 返回全文，且 `capabilities.current` 与 `settings` 的当前 provider/model/polish 一致。窗口拉伸、多 DPI、拖放、导入到导出的完整 GUI 流程和性能仍待验证。

G2 仍需由用户使用自有密钥独立完成「导入文件 → 转写 → 规整 → 导出」并确认；此处的说明不是 G2 通过声明。

## 正式版 1.1.4 功能对照（旧版历史，不代表新架构）

以下只描述旧版 1.1.4 的功能与存储行为；不代表原生分支对旧数据的兼容、迁移或端到端验收。

- **音频转文字**：支持音频格式 WAV、MP3、M4A、FLAC、OGG，以及常见视频容器的音轨提取（MP4、MKV、MOV、AVI、FLV、TS），通过 MiMo ASR API 流式转写
- **本地转码（音视频通吃）**：捆绑精简版 ffmpeg.exe 本地转码（提取音轨 → 16kHz/mono/16bit WAV），取代此前仅有限支持部分编码的纯 Rust 自实现（symphonia/rubato），常见音频与视频容器统一可解；转码过程不上传任何数据
- **AI 规整**：转写结果可一键 AI 规整（修正错别字、补充标点、智能分段），规整中可随时停止
- **多文件并发**：多个音频文件可同时处理，独立进度追踪，文件切换无串扰
- **速率控制**：内置并发信号量 + RPM 滑动窗口，自动排队避免 API 限流
- **分片重试**：每个音频分片独立重试 3 次，失败写入日志
- **导出**：支持导出原文 / 规整文本，自定义保存路径
- **系统托盘**：关闭窗口最小化到托盘，托盘图标点击恢复
- **配置加密**：API Key 使用 Windows DPAPI 加密存储
- **深色/亮色主题**：跟随系统或手动切换
- **流式标签过滤**：SSE 流自动过滤 ` thinking` 思考块和 XML 标签，支持跨 chunk 不完整标签缓冲
- **Markdown 实时渲染**：转写/规整结果实时按内容渲染 Markdown（标题 `#`、加粗 `**`、列表、表格、代码块等），流式输出时 `# 标题` 换行后即渲染为标题，无需等待任务完成；纯文本内容仍走转义快速路径
- **提示词管理**：设置页支持提示词的新增、编辑、删除、上移/下移排序，持久化到 `prompts.json`，重启后保留
- **滚动智能跟踪**：输出时自动跟随底部；向上滚动查看先前内容后，点击「跳转到底部」恢复跟踪，滞回设计避免按钮在滑动时闪烁

## 平台支持（清单 I-03：策略 A）

**运行与发布仅支持 Windows 10/11 x64**；CI 只承诺 Windows。

| 平台 | 状态 | 说明 |
|------|------|------|
| Windows 10/11 x64 | ✅ 支持 | 开发与 CI 的唯一目标平台；NSIS `setup.exe` 由 CI package job 生成并验证（2026-12-16 run #46 已产出 artifact；未发布正式 Release） |
| Linux / macOS | ❌ 不支持 | 编译期 `compile_error!` 给出明确平台不支持提示（DPAPI 与捆绑 ffmpeg.exe 均为 Windows 专属），不承诺可编译/可运行 |

捆绑的 `ffmpeg.exe` 为 Windows 可执行文件，仅随 CI 生成的 `setup.exe` 安装器分发；非 Windows 源码保持合理 `cfg` 隔离但不承诺完整应用编译。

## 支持的服务商

| 服务商 | 转写（ASR） | 规整（Chat） | Base URL |
|--------|------------|-------------|----------|
| 千问AI平台（百炼） | `qwen-audio-3.1-asr-flash` | `qwen3.8-flash` | 固定：转写 `https://maas.qianwenaiapi.com/api/v1`<br>规整 `https://maas.qianwenaiapi.com/compatible-mode/v1` |
| MiMo API | `mimo-v2.5-asr` | `mimo-v2.6-flash` | `https://api.xiaomimimo.com/v1` |
| MiMo Token Plan | `mimo-v2.5-asr` | `mimo-v2.6-flash` | `https://token-plan-cn.xiaomimimo.com/v1` |
| DeepSeek | — | `deepseek-v4-pro`、`deepseek-v4-flash` | `https://api.deepseek.com` |

## 技术栈

| 层 | 技术 |
|---|------|
| 桌面界面 | Rust + eframe/egui（Windows 原生窗口） |
| 业务核心 | Rust、Tokio、reqwest；手动任务与 MCP 共用队列 |
| Markdown | pulldown-cmark 本地解析；不加载 HTML、图片或远程资源 |
| 音视频 | 捆绑精简版 ffmpeg.exe 本地转码 + 纯 Rust WAV 切片/解析 |
| 凭据 | Windows DPAPI 加密存储，界面只显示配置状态 |

ffmpeg.exe 的供应链记录（来源、版本、SHA-256 完整性门禁与更新流程）见 [SECURITY.md](SECURITY.md)。

## 构建、验证与发布

当前主程序由根目录 Cargo workspace 构建；该分支不依赖 Node.js、Tauri 或 WebView2。仓库 CI 是唯一安装包和 Release 出包路径，本地构建目录中的 EXE 只用于开发验证，不是可发布包。

Windows CI 对原生 workspace 执行以下门禁：

```bash
cargo check --workspace --locked
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo build --workspace --locked --release
cargo audit --target-arch x86_64 --target-os windows --deny warnings
```

| Job | 内容 |
|-----|------|
| `rust` | Windows 原生 workspace、ffmpeg 哈希、依赖边界、check/test/Clippy/Release |
| `security` | 源码安装固定版 `cargo-audit 0.22.2`，运行 RustSec 审计 |
| `package` | CI 安装固定版 NSIS 3.13.0 并构建 Windows x64 `setup.exe`；隔离目录静默安装、校验主程序/ffmpeg 哈希和图标，再静默卸载并确认用户数据保留 |

`.github/workflows/ci.yml` 用于 main/master、PR、标签和手动触发。`package` job 仅在 Rust 检查与 RustSec 审计通过后运行：手动触发时只构建、静默安装验收并上传 `setup.exe` artifact；main/tag 的 push 还会由具备写权限的独立 `release` job 发布。2026-12-16 在 `rewrite/egui` 对提交 `e832bb4` 手动触发 run #46 已成功，package job 产出 artifact `tinggao-setup-rewrite-egui`（zip 4,261,795 字节，内含 `tinggao-setup.exe` 4,274,746 字节，30 天保留，当前未过期）；该次 `release` job 因非 main/tag 被跳过，未发布正式 Release。

发布前仍需用户独立完成真实密钥流程「导入文件 → 转写 → 规整 → 导出」，并在安装后核对 ffmpeg 与安装包内 SHA-256 基准一致。G2 未经用户确认不算通过；CI 不运行真实 API 请求。

## 隐私与数据流（清单 D-01）

- **音频转码全程本地**：导入的音频/视频由捆绑的精简 ffmpeg.exe 在本机转码、切片为 16kHz/mono WAV，ffmpeg 无网络能力，不上传任何数据。
- **发送到 ASR 服务商**：切片音频以 Base64 编码随请求发送到**用户自行配置**的 ASR 服务商（见「支持的服务商」）。使用百炼时，请求还会包含已配置的热词、上下文及其他识别参数。
- **本机 MCP**：启用后，同一 Windows 用户下的受信任客户端可查看手动与 MCP 任务记录、读取提示词并发起计费请求，并在每次调用传入的路径与输出目录读写文件；应用不做工作区或路径安全校验，访问权限由调用方负责，导出重名时自动改名不覆盖已有文件。
- **发送到规整服务商**：AI 规整时，转写文本与所选提示词模板发送到**用户自行配置**的规整服务商。
- **新版持久化**：用户数据根目录保持 `%APPDATA%\com.tinggao.assistant`。设置写入 `settings.v2.dpapi`，整份设置文档由 Windows DPAPI 加密；历史写入 `history.v2.dpapi` 并由 DPAPI 加密；提示词写入 `prompts.v2.json` 并原子替换。2026-12-16 Windows CI run #46 已通过 Core 224/224 与 UI 17/17 测试、严格 Clippy 和 Release 构建，覆盖存储路径、凭据隔离、Qwen/MCP 旧字段清理、按任务语种提示、服务商/密钥保存、MCP 无工作区/路径安全校验、`wait` 移除、`task status` 轻量摘要、`capabilities.current` 当前配置字段及队列类型化检查；真实导入到导出窗口链路和真实服务商 Key 流程仍待用户独立验收。
- **旧数据处理**：新版源码不读取、解密或迁移旧 `config.json`（包括 `ENC:` 字段）、`business.v1.dpapi`、`history.v1.dpapi` 或 `prompts.json`；这些旧文件保留，不删除。
- **日志**：
  - 位置：`%APPDATA%\com.tinggao.assistant\logs`。正式版 1.1.4 另有「打开日志目录」入口。
  - 可能包含：时间戳、级别、模块名、任务状态与安全分类错误信息、服务商名/模型名/HTTP 状态码。
  - 明确不包含：API Key 明文、加密前/解密后的 Key、音频文件内容、服务商响应正文（可能回显密钥）或调试正文。发布代码不含调试正文日志。
- **临时切片**：
  - 位置：系统临时目录下应用专属根目录 `%TEMP%\tinggao\` 内的任务子目录（目录名含 pid + 纳秒 + 随机哈希，并写元数据文件甄别归属）。
  - 清理策略：文件移除/任务结束即清理对应目录；应用启动时按元数据清理上次会话遗留的孤儿目录。
  - 残余风险：进程被强制终止（断电/杀进程）时当次临时切片可能残留，将在下次启动清理；敏感场景可手动删除整个 `%TEMP%\tinggao\` 目录。

## 配置与日志位置

| 内容 | 位置（Windows） |
|------|----------------|
| 用户数据根目录（保持不变） | `%APPDATA%\com.tinggao.assistant\` |
| 设置文件 | `%APPDATA%\com.tinggao.assistant\settings.v2.dpapi` |
| 历史文件 | `%APPDATA%\com.tinggao.assistant\history.v2.dpapi` |
| 提示词文件 | `%APPDATA%\com.tinggao.assistant\prompts.v2.json` |
| 日志 | `%APPDATA%\com.tinggao.assistant\logs\` |
| 临时切片 | `%TEMP%\tinggao\` |

## 项目结构

```text
├── Cargo.toml                  # Rust workspace
├── crates/tinggao-core/           # API、媒体处理、队列、配置、MCP 与安全边界
├── crates/tinggao-ui/             # eframe/egui 原生桌面界面
├── crates/tinggao/                # Windows 主程序入口与资源
├── resources/                  # ffmpeg.exe、SHA-256 基准、图标与 manifest
├── setup.nsi                   # NSIS setup.exe 安装与卸载脚本
├── docs/                       # 迁移、产品与验证记录
├── .github/workflows/ci.yml    # Windows CI、RustSec 审计与 NSIS 安装器
└── SECURITY.md                 # 漏洞报告渠道与供应链记录
```


## 版本发布

原生分支版本号以根目录 `Cargo.toml` 的 `[workspace.package].version` 为准。Windows NSIS `setup.exe` 与正式 Release 只由 `.github/workflows/ci.yml` 的 `package` job 生成；本地 `target/` 下的 EXE 是验证产物，不是安装包。主线构建更新 `latest` 滚动 pre-release，版本 tag 发布正式 Release。2026-12-16 `rewrite/egui` 的 run #46 已通过并上传 `setup.exe` artifact，但未发布 Release。

### 发布检查清单

1. 确认 Rust workspace、`Cargo.lock` 与本次提交一致。
2. Windows runner 的 `cargo check`、全工作区测试、严格 Clippy、Release 构建和 `cargo audit --target-arch x86_64 --target-os windows --deny warnings` 全部通过。
3. 确认 CI `setup.exe` 包含 `tinggao.exe`、`resources/ffmpeg.exe` 和 SHA-256 基准；CI 已校验安装器/程序图标、产品名及资源哈希。
4. 下载 CI artifact 后，在隔离目录静默安装；确认文件和开始菜单入口就位，静默卸载后 `%APPDATA%\\com.tinggao.assistant` 用户配置仍保留。
5. G2 必须由用户独立确认真实服务商密钥链路「导入 → 转写 → 规整 → 导出」；单测、CI 和设置页可打开都不能代替确认。
6. 抽查日志与历史记录，不包含 API Key 明文；导出的文本文件按明文数据妥善保管。
7. 2026-12-16 本分支 run #46 已运行 GitHub Windows CI、通过全部门禁并产出、上传 CI `setup.exe` artifact；未发布 Release。已核对主窗口、底部设置入口、平铺设置页、语种选择弹窗、MCP 设置页移除旧字段与主题背景同步，并用已安装程序 `--mcp` 实测工具目录不含 `wait`、`task status` 为轻量摘要、`records` 返回全文且 `capabilities.current` 与 `settings` 一致；导入到导出交互链路、DPI、拖放、性能和 G2 仍待用户独立验收，G2 尚未通过。

## 安全与漏洞报告

见 [SECURITY.md](SECURITY.md)。请勿在公开 issue 提交安全漏洞或附带 API Key / 音频 / 日志原文。

## 致谢

- [MiMo-Code](https://github.com/XiaomiMiMo/MiMo-Code) — MiMo API 参考实现
- [Joyi-code/DeepSeekMonitorWindows](https://github.com/KerryChia/DeepSeek_Monitor_for_Windows) — 系统托盘与窗口管理参考
- [KerryChia/DeepSeek_Monitor_for_Windows](https://github.com/Joyi-code/DeepSeekMonitorWindows/commit/ce26946cfc09dfd08a91367bf42578fe02dc0445) — 托盘点击首次唤出窗口修复
- [Marked](https://github.com/markedjs/marked) — Markdown 渲染（MIT License）
