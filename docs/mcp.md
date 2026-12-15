# 内置 MCP

在主应用设置中选择可信的本地工作区目录，开启 MCP。不要把整个磁盘、含密钥或包含其他项目的目录作为根。将正在运行的应用程序绝对路径作为 stdio 客户端的 `command`，`args` 为 `["--mcp"]`。请使用 UTF-8 读写标准输入输出。

```json
{"mcpServers":{"mimo":{"command":"C:/Apps/MiMo/mimo-asr-assistant.exe","args":["--mcp"]}}}
```

以上仅为路径示例。主程序必须正在运行；同一 EXE 的 `--mcp` 模式只将标准输入输出转接至本机 Windows 命名管道，不需要 Node、Python 或监听 HTTP 端口。关闭主进程即断开。信任边界是当前 Windows 用户，不是单个 AI 客户端；启用前请确认同一用户下运行的客户端可信。开启后客户端可以查看应用记录和提示词，包括手动记录，并发起计费操作。

## 常用调用

1. 标准 MCP `initialize`、`notifications/initialized`、`tools/list`，然后用 `tools/call` 调用 `capabilities`、`settings` 和 `queue`。密钥只显示掩码。`set_key` 参数 `{"provider":"qwen"}` 仅唤起应用，请在本机填入，之后用 `settings` 检查。切勿向 AI 发送密钥。
2. `configure` 每次提交一个设置，例如 `{"provider":"qwen"}`、`{"concurrency":2}` 或 `{"qwen":{"speaker_diarization_enabled":true,"language_hints":[],"keep_dialect":false}}`。多字段百炼参数变更需要本机确认。`qwen` 只接受识别参数，不接受 `base_url`、`region` 或 `workspace_id`；官方地址固定，API Key 决定业务空间。切片沿用原选项，RPM 上限为应用保守值 90。服务端原生润色不提供开关。
3. `submit` 示例 `{"paths":["会议.wav","复盘.mp4"]}`。调用方启动目录在已授权根内时作为工作目录，否则使用授权根；可配置默认输出目录或按次传 `output_dir`。默认在工作目录按源文件名建子目录。禁止目录穿越、设备路径和链接跳转。输入按项返回回执，重复提交应先查原记录。
4. `records` 不传参数列出记录，传 `id` 取详情。`wait` 传 `id` 与可选的 `timeout_seconds`（1 至 30）；`timed_out` 仅代表等待到期。长任务可继续等待。`task` 的 `action` 支持 `pause`、`resume`、`cancel`、`retry`。主程序重启不假定在途请求成功，请查看记录再重试。
5. `prompts` 的 `action` 支持 `list`、`select`、`create`、`update`、`sort`。`polish` 可指定 `prompt_id`，`cancel_polish` 停止规整。规整会将文本与提示词发送至所选模型。
6. MCP 转写自动导出 `txt`、`json`、`meta`。`export` 可再传 `formats`、`speakers` 和 `output_dir`；`open_output` 打开记录输出目录。每片的说话人编号独立，必须以片序号和 `speaker_id` 共同定位。MiMo 不提供的字段不能作为真实时间戳使用。

不提供任意文件、URL、进程或数据库操作。不允许 MCP 自行修改授权根、启用服务或删除数据。关闭 MCP 不取消已经进入应用队列的业务任务。
