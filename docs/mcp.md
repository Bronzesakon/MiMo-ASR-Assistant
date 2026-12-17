# 内置 MCP

在主应用“设置 → MCP”中开启内置 MCP，无需预先配置工作区或默认输出目录。将正在运行的应用程序绝对路径作为 stdio 客户端的 `command`，`args` 为 `["--mcp"]`。设置页会自动探测并显示“当前安装路径（自动探测）”，同时给出以该路径为 `command` 的“MCP 配置示例”JSON（可点击“复制配置示例”）；若路径探测失败，示例中的 `command` 会显示占位路径，需要手动改为实际安装路径。请使用 UTF-8 读写标准输入输出。MCP 初始化响应的 `serverInfo.name` 为 `TingGao`；`submit` 入队前会探测并记录文件大小与时长，供任务摘要显示。

```json
{"mcpServers":{"TingGao":{"command":"C:/Apps/TingGao/tinggao.exe","args":["--mcp"]}}}
```

以上仅为路径示例。主程序必须正在运行；同一 EXE 的 `--mcp` 模式只将标准输入输出转接至本机 Windows 命名管道，不需要 Node、Python 或监听 HTTP 端口。关闭主进程即断开。信任边界是当前 Windows 用户，不是单个 AI 客户端；启用前请确认同一用户下运行的客户端可信。开启后客户端可以查看应用记录和提示词，包括手动记录，并发起计费操作，也可以在每次调用指定的目录读取音视频、写入新的导出文件。应用不再做工作区限制或路径/链接/媒体头安全校验，文件访问权限由 agent 的权限管理负责；导出文件为明文。

## 常用调用

1. 标准 MCP `initialize`、`notifications/initialized`、`tools/list`，然后用 `tools/call` 调用 `capabilities`、`settings` 和 `queue`。`capabilities.current` 表示当前生效的 `provider`、`model` 与 `polish`；同一响应里的 `providers`、`qwen`、`mimo` 只是静态能力目录（`qwen.rate_limits` / `mimo.rate_limits` 给出官方 RPM/TPM 与程序侧并发/RPM 上限，`tpm_enforced:false`），不代表当前选择，实际配置以 `settings` 为准。密钥只显示掩码。`set_key` 参数 `{"provider":"qwen"}` 仅唤起应用，请在本机填入，之后用 `settings` 检查。切勿向 AI 发送密钥。
2. `configure` 每次提交一个设置，例如 `{"provider":"qwen"}`、`{"mimo_concurrency":4}`、`{"qwen_rpm":300}` 或 `{"qwen":{"speaker_diarization_enabled":true,"keep_dialect":false}}`。MiMo 与 Qwen Flash 的并发/RPM 独立配置：`mimo_concurrency`（1–8，默认 8）、`mimo_rpm`（1–90，默认 90；官方 100 RPM / 10K TPM）、`qwen_concurrency`（1–32，默认 16；官方未公布并发上限）、`qwen_rpm`（1–540，默认 540；官方 600 RPM、未列 TPM）。旧的共享 `concurrency`/`rpm` 字段已移除。两个 ASR 模型各持一个独立限流器，分别维护 60 秒 RPM 滑动窗口，互不占用额度；当前只按并发与 RPM 限流，不按 TPM 记账。多字段百炼参数变更需要本机确认。`qwen` 只接受全局识别参数（`speaker_diarization_enabled`、`keep_dialect`、`vocabulary`、`vocabulary_id`、`context`），不接受 `base_url`、`region`、`workspace_id`、`sse` 或 `language_hints`；官方地址固定，API Key 决定业务空间，SSE 固定启用。语种提示不进入全局配置，由每次转写按文件/任务传入。应用设置和 MCP 均不提供工作区目录、默认输出目录或 SSE 开关。切片沿用原选项。服务端原生润色不提供开关。
3. `submit` 示例 `{"paths":["C:/音频/会议.wav","D:/项目/复盘.mp4"],"output_dir":"D:/转写输出"}`；可选 `language_hints`（百炼 Flash 语种提示数组，最多 4 个受支持的语种代码，不传或空数组为自动识别，分离说话人时不可用），应用于本次提交的任务。`paths` 与 `output_dir` 每次调用必填；输入路径可以是绝对路径或相对路径，相对路径按 MCP 客户端启动工作目录解析（`output_dir` 同理）。应用只检查输入文件存在且为普通文件、输出路径可用，并在导出时创建缺失的输出目录；不再做工作区、盘符、设备路径、ADS、穿越、链接/重解析点、硬链接或媒体头的安全校验，访问权限和输入格式由 agent/调用方自行保证。输入按项返回回执，重复提交应先查原记录。
4. `records` 不传参数列出记录，传 `id` 取详情：始终完整返回 `text` 与 `polished_text`，以及摘要、用量、分片句子和说话人信息。为避免客户端响应过大，默认省略逐词时间轴 `chunks[].sentences[].words`；需要时传 `include_words:true`，并可用 `chunk_start` / `chunk_limit` 对 `chunks` 分页（分页时响应附带 `chunk_start` 与 `chunk_total`）。`task` 的 `action` 支持 `status`、`pause`、`resume`、`cancel`、`retry`：`status` 按任务 ID 返回轻量摘要（状态、进度、规整阶段、错误、模型与时长，不含正文和分片），可在排队、运行、暂停和已结束后日常查询；进入终态后再用 `records` 取全文或 `export` 导出。不提供阻塞等待工具。主程序重启不假定在途请求成功，请查看记录再重试。
5. `prompts` 的 `action` 支持 `list`、`select`、`create`、`update`、`sort`。`polish` 不传 `prompt_id` 时使用当前选中提示词；显式传 `prompt_id` 只对本次规整生效，不改变当前选中项（需要切换选中项请调用 `prompts` 的 `select`）。`cancel_polish` 停止规整。规整会将文本与提示词发送至所选模型。
6. MCP 转写完成时自动导出**仅原文 TXT**（`<文件名>.txt`，不生成 JSON、meta 或 Markdown 文件）到该任务提交时指定的 `output_dir`。`export` 的 `formats` 可省略（默认 `["txt"]`）：`"txt"` 导出转写原文 TXT（`speakers` 控制是否附带说话人分片标注）；`"md"` 导出规整稿 Markdown；`"polished_txt"` 导出规整稿 TXT；`md`/`polished_txt` 原样写入 `polished_text`，记录暂无规整结果时返回明确错误，不生成 JSON/meta。可组合多个格式（最多 3 个且不重复），原文文件名为 `<文件名>.txt`，规整稿为 `<文件名>_规整.md` / `<文件名>_规整.txt`；同名文件冲突时自动追加 ` (1)` 等后缀，不覆盖已有文件。`output_dir` 省略时使用记录保存的输出目录；`open_output` 打开记录输出目录。每片的说话人编号独立，必须以片序号和 `speaker_id` 共同定位。MiMo 不提供的字段不能作为真实时间戳使用。

不提供任意文件读取接口、URL、进程或数据库操作。不允许 MCP 自行修改 MCP 开关、服务商密钥或删除数据；输入与导出路径由调用方直接提供，访问权限由客户端权限管理负责。关闭 MCP 不取消已经进入应用队列的业务任务。转写任务遇到 HTTP 429 限流时会自动重试等待（不限制尝试次数，遵循退避封顶并响应取消/暂停），其他临时错误的自动重试最多 3 次。
