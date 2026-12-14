# 验证范围

基线 `608b766`，Windows 10/11 x64。此报告区分文档核对、静态检查和运行测试。

| 项目 | 状态 | 依据或尚缺条件 |
|---|---|---|
| Flash 模型、限制、HTTP、SSE、语言、热词、Token 计价和 RPM | 已验证（官方文档） | [能力矩阵与来源](qwen-flash.md)，不是账号实测 |
| 两位中文说话人、方言、上下文和热词差异 | 未验证 | 缺获准提交的会议与方言样本，未调用付费服务 |
| 长音频边界、暂停恢复、同步/SSE 等价、真实用量 | 未验证 | 需长音频与已授权百炼账号，核对源时间轴与输出 |
| 原生润色开关 A/B、跨片统一人物 ID | 无法支持 | API 无独立开关；本产品仅按片标注，不进行声纹合并 |
| 规整质量、费用与 MiMo 回归 | 未验证 | 真实账号、样本及运行环境未验证 |
| MCP 三任务并发二、托盘重开、禁用、审计、异常和受限文件操作 | 未验证 | 需实际运行 Windows 应用、标准客户端和独立测试工作区 |
| 前端类型检查、ESLint、差异空白检查 | 已验证（迁移前工作区） | `vue-tsc --noEmit`、`eslint src`、`git diff --check` 通过；Rust 迁移后旧前端尚未删除 |
| 前端单测 | 已验证（迁移前工作区） | Vitest：8 个文件共 56 项通过；不代表 Windows 真机验收 |
| 新 Rust 工作区依赖图 | 已验证（本机 + CI） | Windows GNU `cargo metadata --locked`：243 个包、3 个成员、禁止依赖 0；CI 运行 `49204621688` 已通过依赖和测试清单门禁 |
| 新 Rust 核心单元测试 | 已验证（本机） | `cargo test --workspace --locked --offline`：223 项通过；包含旧版 217 项测试及新增队列、事件、历史恢复、短路径和导出保护回归 |
| Windows 8.3 短路径输入校验 | 已验证（本机 + 修复复现） | 长名和短名目录各运行输出测试组 6/6 通过；修复前 CI 失败的两项已复现，修复后本机通过 |
| 严格 Clippy | 已验证（本机） | GNU `cargo clippy --workspace --locked --all-targets -- -D warnings` 退出码 0；远端新提交尚待 CI |
| Release 构建与资源哈希 | 已验证（本机） | GNU `cargo build --workspace --release --locked --offline` 通过；`target/G2/mimo-asr-assistant.exe` 8,734,208 字节，捆绑 ffmpeg SHA-256 为 `563b70c1ddd42bcddf3b5edabacec2fdd0edb61d81175b2816a922135723ba47` |
| 旧配置、DPAPI、提示词、转码、转写、规整、TXT 导出和历史 | 已验证（本机隔离副本） | 复制 `%APPDATA%\\com.mimo.asr.assistant\\config.json`、`prompts.json` 到 `target/g2-smoke`；使用合成中文语音和原配置内已有受保护凭据，约 12.65 秒链路成功。明文 Key 未输出、未离开本机 |
| 安装包、托盘、单实例、DPI、MCP 在线调用 | 未验证 | 当前只有裸 Release EXE 与 `--mcp` 离线错误路径；需 Windows 桌面人工验收和标准客户端连接 |
