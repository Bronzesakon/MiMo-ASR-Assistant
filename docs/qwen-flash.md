# Qwen-Audio 3.1 Flash 能力矩阵与接入边界

2026-12-15 按[千问AI平台文档](https://platform.qianwenai.com/docs/developer-guides/getting-started/introduction)重新核对 Base URL；其余能力边界沿用 2026-12-14 核对记录。以下为官方接口契约和产品设计，不是实测通过声明。唯一 Qwen 转写模型 `qwen-audio-3.1-asr-flash`；默认转写仍是 MiMo。新配置默认采用 `qwen3.8-flash` 规整，保留已有模型选择。两项服务共用平台 API Key，路径与协议各自独立；官方地址固定，设置中无需填写地域、Workspace 或 Base URL，API Key 决定业务空间。

## 原生窗口范围

Phase 2 的设置窗口支持选择转写服务、密钥和说话人分离，并提示固定官方地址。下表中的方言、语言提示、热词、上下文和结构化时间轴属于接入设计，完整窗口控件尚未恢复。当前 MCP 参数见[调用说明](mcp.md)。

| 能力 | 官方契约与限制 | 产品处理 |
|---|---|---|
| HTTP | 统一 Base URL `https://maas.qianwenaiapi.com/api/v1`，同步端点 `POST https://maas.qianwenaiapi.com/api/v1/services/aigc/multimodal-generation/generation`，Bearer；OpenAI 兼容规整 Base URL 为 `https://maas.qianwenaiapi.com/compatible-mode/v1` | 显式选择服务商，不猜 Key 前缀；密钥独立加密，模型固定。官方地址固定，不接受用户传入 Base URL；设置无需填写地域或 Workspace，API Key 决定业务空间 |
| 本地音频 | 每次一个文件，≤5 分钟，≤2 GB，采样率不限；分离仅单声道。当前非实时规格表未单列本型号 Base64 上限，独立网关阈值待验证，不能套用 Qwen3-ASR 的 10 MB | 本地单声道 16 kHz WAV，限制原始及编码后体积，含重叠也不超限。最后一条 `user.content` 放 `type: input_audio`、`input_audio.data: data:audio/wav;base64,…`；参数 `format: wav`、`sample_rate: "16000"` |
| 同步及 SSE | `X-DashScope-SSE: enable` 仍可能返回 application/json。SSE 的 `output.text` 是累计量；`output.sentence` 是当前句，`sentence_id` 从 1 起，`sentence_end` 前 `end_time` 可空 | 按响应类型解析，修订覆盖旧值，不能逐帧追加，不能把未完成帧当成功；同一请求的 usage 不逐帧累加。前后端均固定启用 SSE（请求始终携带 `X-DashScope-SSE: enable`），设置与 MCP 不再提供 `sse` 字段或关闭开关 |
| 说话人 | `speaker_diarization_enabled` 默认 false。开启后 `output.sentences[]` 含历史和当前句，结构与 `output.sentence` 一致；两者及各自 `words[]` 均可有 `speaker_id`，关闭时可省略或 null。0 是有效编号 | 分片序号 + 片起止时间 + 片内 ID；不合并不同请求的人物身份。关闭分离时不伪造标签 |
| 时间轴 | 句、词 `begin_time/end_time` 为毫秒，词含 `text`、`punctuation`；未分离以 `fixed` 判断词时间稳定性 | 词、句加实际片起点，重叠区仅保留一次；保留分片原始范围；同步若只返回当前句，不能编造历史句时间 |
| 方言与语种 | `keep_dialect` 默认 false 转普通话，true 保留表达；`language_hints` 由点击文件“转写”时的弹窗按任务选择，可省略（自动识别），最多 4 个；不再属于全局设置或 MCP `configure`。分离说话人时两者均失效 | UI 按文件提供选择并明示互斥，冲突请求拒绝。方言通过中文或自动识别，不虚构单独方言代码 |
| 原生润色 | 官方说明可整理语气词、重复与自我纠正。HTTP 参数表无独立润色字段，也没声明每次必然改写 | 模型自动处理，不能承诺逐字原声或做开关 A/B。仅可对照人工原稿观察；与另行启动的 MiMo 规整区分 |
| 热词 | `vocabulary` 对象，权重 1–5 或 50，超级热词最多 50；`vocabulary_id` 引用预编译表（账号共享最多 50 表）。每表/请求最多 2000 个，合并超限随机取 2000。非纯 ASCII 含空格≤15 字符，纯 ASCII ≤7 段 | 校验即时词和权重，提示合并限制，不能凭 ID 推断远端词数 |
| 上下文 | `user` 的 `input_text` 先于可选 `assistant` 的 `text`，各至多 5 条，每轮合计 ≤400 字符；超出会被截断 | 逐轮校验，不静默截断 |
| 用量、限流 | `usage.duration` 秒；`input_tokens`、`output_tokens`、`total_tokens`。北京每百万输入/输出 0.8/2.7 元，新加坡 1.094/3.427 元；官方限流表的 ASR 项仅列 RPM：北京/新加坡均 600 RPM，**未列出 TPM**，也未给出并发上限；实际仍受账号配额约束 | 按请求汇总 Token，区分源文件时长与含重叠的计费调用，不按秒报价；重试也要限流。应用侧仅按并发与 RPM 限流，不按 TPM 记账；Qwen Flash 与 MiMo 各自保存并发/RPM 配置并各持一个独立限流器，分别维护独立的 60 秒 RPM 滑动窗口（默认 16 并发、540 RPM 上限，可调并发 1–32、RPM 1–540；实测 12 并发已频繁触发 429，稳定无重试建议 4–5 并发） |
| 错误 | 400 参数、401 鉴权、403 权限、429 请求频率或额度、5xx 服务异常 | 参数/权限/欠费提示修正；HTTP 429 限流（如 `Throttling.RateQuota`）默认不限制尝试次数自动重试：优先使用 `Retry-After`，否则 2→4→8→16→32→60 秒退避加 0~500ms 抖动并封顶 60 秒，可被取消/暂停即时打断；额度不足/欠费类不可恢复错误不重试，其他临时错误最多 3 次尝试。日志与错误详情只包含脱敏后的状态码及 `code`/`message`/`request_id`，不回显请求、密钥或原始错误体 |

语言代码（59）：`zh en ja ko vi th id ms tl hi ar fr de es pt ru it nl sv da fi no el pl cs hu ro bg hr sk tr fa mr ml ne ky az ka hy sl sq et lv lt ca eu gl or dv as kmr tig fy ba be tt ia mhr tok`。

中文：普通话、粤语、吴语、闽南语、客家话、赣语、湘语、晋语；中原、西南、冀鲁、江淮、兰银、胶辽、东北、北京、港台等，含河南、陕西、湖北、四川、重庆、云南、贵州、广东、广西、河北、天津、山东、安徽、南京、江苏、杭州、甘肃、宁夏等地区口音。

排除：Filetrans 依赖公网可访问 URL 与异步任务，不走本地 Data URI；Streaming/Message 为实时输入场景。无 VAD、音轨选择、其他 Qwen 型号或智谱接入。

### Filetrans 异步模型调研（2026-12-16）

- 官方模型 `qwen-audio-3.1-asr-flash-filetrans` 同样支持说话人分离，且是模型本身的能力（华北2 北京与新加坡模型页均标注“说话人分离 支持”）；单声道音频，参数为 `diarization_enabled: true`，结果位于 `transcripts[].sentences[].speaker_id`（同步短音频模型使用 `speaker_diarization_enabled: true` 与 `output.sentences[].speaker_id`）。
- Filetrans 为异步任务：提交时 `input.file_urls` 只接受公网可访问的音频/视频 URL（单次 1 个，支持 ≤2 GB、≤12 小时），轮询 `/tasks/{task_id}` 获取状态，成功后从 `transcription_url`（有效期 24 小时）下载转写 JSON；不支持 SSE；支持即时热词、预编译热词与上下文增强。官方建议开启说话人分离时音频不超过 2 小时，否则可能识别失败或超时。
- 与当前实现的差异：本项目使用同步短音频模型并在本地切片、以 Data URI 上传，因而说话人编号只在本地分片内有效；Filetrans 对整份音频异步转写并返回说话人编号，不受本地切片边界影响（官方未承诺跨文件/跨任务的同一人身份一致）。由于需要公网音频 URL 和异步结果下载，Filetrans 尚未接入；不能混用两个模型的参数名或把 Filetrans 的说话人编号视作跨文件身份。

## 原工程与差距（基线 608b766）

- `audio`、`base64`、`commands/transcribe.rs`：转码后按序消费，首次执行与检查点恢复有两个调用点；需同时路由，避免恢复后回落到 MiMo 或丢失片偏移。
- `FileList.vue` 与 `state.rs`：按文件触发，注册表防重；旧基线 `rate_limiter.rs` 管请求许可（转写 8、规整 3，各 90 RPM），并非文件 FIFO。需要共用入队、暂停恢复、取消与失败重排。（当前原生版已将 MiMo 与 Qwen Flash 的并发/RPM 拆分独立配置并各自维护 RPM 窗口，规整仍为 3 并发/90 RPM。）
- `config_store.rs`：已有 DPAPI 和快照；扩展配置须兼容旧数据。`commands/chat.rs`、提示词仓库及快照继续用于规整。
- `files.ts`、`taskReducer.ts`：现有运行标识、代际及事件顺序机制可复用；内存记录不足以跨重启恢复。`useExportFlow.ts` 已有手动 TXT/MD，缺结构化结果、受限目录和自动无覆盖导出。
- 迁移前没有内置 MCP；现分支业务入口与 UI 共用队列。按最新要求已移除 MCP 工作区授权根和默认输出目录，每次调用由客户端直接传入路径与输出目录，应用侧路径安全校验由 agent 权限管理替代。

## 官方来源

[千问AI平台入门与 Base URL](https://platform.qianwenai.com/docs/developer-guides/getting-started/introduction) · [非实时语音识别](https://platform.qianwenai.com/docs/developer-guides/speech/asr) · [Qwen-Audio ASR HTTP API](https://platform.qianwenai.com/docs/api-reference/speech-recognition/qwen-audio-asr/http-api) · [模型页](https://platform.qianwenai.com/docs/models/qwen-audio-3-1-asr-flash) · [模型与地域价格](https://help.aliyun.com/zh/model-studio/qwen-audio-3-1-asr-flash) · [语种与方言](https://help.aliyun.com/zh/model-studio/asr-model) · [音频规格与非实时识别](https://help.aliyun.com/zh/model-studio/non-realtime-speech-recognition-user-guide) · [热词与上下文](https://help.aliyun.com/zh/model-studio/improve-asr-accuracy) · [计费](https://help.aliyun.com/zh/model-studio/model-pricing) · [限流](https://help.aliyun.com/zh/model-studio/rate-limit) · [错误码](https://help.aliyun.com/zh/model-studio/error-code)
