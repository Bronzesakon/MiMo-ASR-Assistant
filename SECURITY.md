# 安全政策（SECURITY）

## 支持版本

| 版本 | 状态 |
|------|------|
| 最新 1.1.x | 支持（接收安全修复） |
| 更早版本 | 不支持，请升级 |

## 漏洞报告方式

- 请使用 **GitHub Security Advisory 私密报告**（仓库 → Security → Advisories → Report a vulnerability）私下提交漏洞。
- **不要**在公开 issue / discussion 中报告安全漏洞。
- 报告中**不要附带**：真实 API Key、用户音频文件、转写正文、日志原文。如需示例，请使用脱敏占位数据（如 `sk-REDACTED`）。
- 项目尚未建立专用安全邮箱；请勿假定任何邮箱地址。以上 GitHub 渠道为当前唯一官方入口。

## 预计响应流程

1. 收到报告后尽快确认接收（目标 7 天内，尽力而为，不构成 SLA）。
2. 评估影响面与复现条件，必要时与报告者私下沟通补充细节。
3. 修复并发布新版本后，按 GitHub 流程发布 Security Advisory 并向报告者致谢（除非报告者要求匿名）。

## 捆绑 ffmpeg.exe 供应链记录（清单 I-02/D-01）

`rewrite/egui` 工作区使用根目录的 `resources/ffmpeg.exe` 与 `resources/ffmpeg.exe.sha256`。迁移分支的 Windows 检查要求两者同时存在，构建校验位于 `crates/tinggao-core/build.rs`，运行时校验位于 `crates/tinggao-core/src/ffmpeg_exe.rs`。安装态的 ffmpeg SHA-256 与短音频转码已由 Windows CI 的 NSIS 安装器验收（2026-12-16 run #46，提交 `e832bb4`）覆盖。旧框架的审计例外不自动沿用到新依赖树。

以下路径及例外登记仅对应 1.1.4 正式版。`rewrite/egui` 已移除 `src-tauri/` 及其审计例外，旧命令不适用于该分支。

| 项 | 内容 |
|----|------|
| 当前文件 | `resources/ffmpeg.exe`（受版本控制） |
| 当前哈希 | `resources/ffmpeg.exe.sha256` |
| 当前构建校验 | `crates/tinggao-core/build.rs` |
| 当前运行校验 | `crates/tinggao-core/src/ffmpeg_exe.rs` |
| 旧版文件 | `src-tauri/resources/ffmpeg.exe`，仅作为 1.1.4 历史记录，不是迁移分支输入 |

**双重完整性门禁**：

1. 构建期：`crates/tinggao-core/build.rs` 校验 EXE 与 SHA-256 基准；缺失或不匹配时硬失败。
2. 运行期：`crates/tinggao-core/src/ffmpeg_exe.rs` 定位 EXE 后再次校验 SHA-256。

**SHA-256 更新流程**（更换 `resources/ffmpeg.exe` 时）：

```powershell
Get-FileHash resources\\ffmpeg.exe -Algorithm SHA256
# 将 64 位十六进制 Hash 写入 resources/ffmpeg.exe.sha256
# EXE 与基准文件必须在同一提交内成对变更
```

**攻击面说明**：ffmpeg.exe 仅处理用户主动导入的本地文件；以参数数组方式启动（无 shell 解释）、stderr 限长抽干、独立超时与取消（进程树终止）；不发起任何网络连接。残余风险主要来自恶意构造的媒体文件触发解码器漏洞，故构建保持精简配置并及时跟进 FFmpeg 上游安全公告。

## 原生工作区 RustSec 审计记录（2026-12-14；依赖调整前）

本机使用 `cargo-audit 0.22.2` 对 `Cargo.lock` 的 468 个锁定依赖扫描，加载了 1,644 条 advisory。`cargo audit --deny warnings` 以退出码 1 结束，报告以下 4 条 `unmaintained` 公告；这不是通过结果：

| Advisory | Crate / 版本 | 影响与现状 |
|----------|--------------|------------|
| RUSTSEC-2026-0543 | `chrono 0.4.46` | 当前 `tinggao-core` 的直接依赖，用于本地日志时间、MCP 记录、临时文件名及提示词损坏证据时间戳；公告标记所有版本未维护，暂无修复版本。 |
| RUSTSEC-2026-0371 | `zbus_names 4.3.5` | Linux 桌面依赖链；本机 Windows GNU 目标依赖树中未出现。 |
| RUSTSEC-2026-0370 | `zvariant 5.15.1` | Linux 桌面依赖链；本机 Windows GNU 目标依赖树中未出现。 |
| RUSTSEC-2026-0372 | `zvariant_derive 5.15.1` | Linux 桌面依赖链；本机 Windows GNU 目标依赖树中未出现。 |

扫描期间 Cargo 多次无法在时限内查询 crates.io 包的 yanked 状态，因此撤回状态检查不完整；此轮也未运行 GitHub Windows/MSVC CI。此记录反映 2026-12-14 的依赖树，不代表当前工作区审计结果；**该历史审计结论已撤销**，2026-12-16 Windows CI run #46 已通过定向审计（见上）。旧版 1.1.4 的豁免不适用于原生工作区。

**当前审计状态（2026-12-16，已由 CI 验证）**：源码、manifest 与锁文件已移除 `chrono` 及仅由其引入的时间依赖。提交 `e832bb4` 的 [Windows CI run #46](https://github.com/Bronzesakon/TingGao/actions/runs/49798626962) 中，`security` job 先校验 `.cargo/audit.toml` 的 3 条 Linux-only AT-SPI/DBus 忽略项（RUSTSEC-2026-0370、RUSTSEC-2026-0371、RUSTSEC-2026-0372）不在 `x86_64-pc-windows-msvc` 目标依赖图中，再用固定版 `cargo-audit 0.22.2` 运行 `cargo audit --target-arch x86_64 --target-os windows --deny warnings` 并通过。该工具不能区分 GNU/MSVC ABI，未在本机 GNU 目标单独复跑此审计；上方 2026-12-14 的本机失败记录已被本次 CI 结果取代，仅作依赖调整前历史。

## 历史：正式版 1.1.4 依赖审计记录（不代表原生工作区）

以下结果仅对应旧版 1.1.4，已撤销对 `rewrite/egui` 原生依赖树的适用性。原生工作区的 `cargo audit` 已由 2026-12-16 Windows CI run #46 按 Windows 目标执行并通过（见上）；不可沿用旧版的“0 漏洞”结论或下列豁免。

- `npm audit --omit=dev`：**0 漏洞**。历史修复均由锁文件升级传递依赖完成：PostCSS high 于 2026-08 升至 8.5.25（来自 vite / @vue/compiler-sfc）；nanoid high（GHSA-2v37-7h3g-55p8，size 为 0 时自定义生成器可能死循环）于 2026-09-10 升至 3.3.18（来自 vite → postcss）；2026-11-12 升至 `vue` / `@vue/*` 3.5.45（GHSA-g2v6-rqmx-r4w6 服务端渲染 XSS）、`dompurify` 3.4.17（5 项 DOM XSS 公告，含 critical GHSA-p98j-92pf-mc4p）、`source-map-js` 1.2.2（GHSA-68fv-2mgg-jv7q）。
- `cargo audit --deny warnings`：已接入 CI security job，cargo-audit 固定为 **0.22.2**（原 0.21.2 已弃用：该版本无法解析 advisory-db 中新增的 CVSS 4.0 条目，`error loading advisory database: unsupported CVSS version: 4.0`，与漏洞无关却恒使 job 失败）。
- 2026-09-10 锁文件升级已消除全部可修复项：`anyhow` 1.0.102 → 1.0.104、`event-listener` 5.4.1 → 5.4.2、`h2` 0.4.15 → 0.4.19、`plist` 1.9.0 → 1.10.1（带动 `quick-xml` 0.39.4 → 0.42.0）。
- 2026-11-12 锁文件升级：`rustls` 0.23.40 → 0.23.46（RUSTSEC-2026-0285 / 0346 / 0348 / 0349）、`rustls-webpki` 0.103.13 → 0.103.16（RUSTSEC-2026-0382）、`tokio` 1.52.3 → 1.54.1（RUSTSEC-2026-0386）、`rustix` 1.1.4 → 1.1.6（RUSTSEC-2026-0486）、`async-executor` 1.14.0 → 1.14.1（yanked）、`zbus` 5.16.0 → 5.19.0（属性链同步）。该次历史扫描报告 0 漏洞（非原生工作区结果）。
- 其余 10 条 warning 均无可用修复，按旧版清单 ID 精确豁免（仅供 1.1.4 历史审计追溯；不应用于原生工作区）。

### 已登记例外（到期需复查）

| Advisory | Crate / 版本 | 类型 | 豁免原因 | 上游链接 | 到期日期 | 负责人 |
|----------|--------------|------|----------|----------|----------|--------|
| RUSTSEC-2024-0429 | glib 0.18.5 | unsound | Linux GTK 链，Windows 目标不编译；修复需 gtk-rs 0.20，只能随 tauri 上游升级 | https://rustsec.org/advisories/RUSTSEC-2024-0429 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2024-0370 | proc-macro-error 1.0.4 | unmaintained | 经 glib-macros / gtk3-macros 进入 Linux GTK 链，Windows 目标不编译 | https://rustsec.org/advisories/RUSTSEC-2024-0370 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2025-0075 | unic-char-range 0.9.0 | unmaintained | 经 tauri-utils → urlpattern 0.3 引入，上游未发布替代版本 | https://rustsec.org/advisories/RUSTSEC-2025-0075 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2025-0080 | unic-common 0.9.0 | unmaintained | 同上（urlpattern 0.3 依赖链） | https://rustsec.org/advisories/RUSTSEC-2025-0080 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2025-0081 | unic-char-property 0.9.0 | unmaintained | 同上（urlpattern 0.3 依赖链） | https://rustsec.org/advisories/RUSTSEC-2025-0081 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2025-0098 | unic-ucd-version 0.9.0 | unmaintained | 同上（urlpattern 0.3 依赖链） | https://rustsec.org/advisories/RUSTSEC-2025-0098 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2025-0100 | unic-ucd-ident 0.9.0 | unmaintained | 同上（urlpattern 0.3 依赖链） | https://rustsec.org/advisories/RUSTSEC-2025-0100 | 2026-12-10 | @Bronzesakon |
| RUSTSEC-2026-0370 | zvariant 5.15.1 | unmaintained | 经 tauri-plugin-opener / tauri-plugin-single-instance → zbus 5 引入，Linux 目标才编译；上游无替代版本 | https://rustsec.org/advisories/RUSTSEC-2026-0370 | 2027-02-12 | @Bronzesakon |
| RUSTSEC-2026-0371 | zbus_names 4.3.5 | unmaintained | 同上（zbus 5 依赖链，Linux 目标才编译） | https://rustsec.org/advisories/RUSTSEC-2026-0371 | 2027-02-12 | @Bronzesakon |
| RUSTSEC-2026-0372 | zvariant_derive 5.15.1 | unmaintained | 同上（zbus 5 依赖链，Linux 目标才编译） | https://rustsec.org/advisories/RUSTSEC-2026-0372 | 2027-02-12 | @Bronzesakon |

**复查要求**：到期前重跑 `cargo audit --deny warnings`，若上游已发布修复（tauri 升级 gtk-rs / urlpattern 换依赖），则升级依赖并删除对应 ignore；否则重新评估风险并顺延到期日期。豁免仅限上表 ID，任何新增 advisory 仍会阻断 CI。

- moderate/low 级别暂缓项登记：（暂无）。

## 持久化、密钥与数据边界（2026-12-15；已由 Windows CI 验证单元测试与安装器，G2 待用户确认）

新版保持用户数据根目录 `%APPDATA%\com.tinggao.assistant`，源码仅使用新格式，不读取、解密或迁移旧 `config.json`（含 `ENC:` 密钥字段）、`business.v1.dpapi`、`history.v1.dpapi` 或 `prompts.json`。旧文件留在原处，不自动删除。

当前存储文件：

- `settings.v2.dpapi`：整份设置文档由当前 Windows 用户的 DPAPI 加密；运行时设置从缓存读取。
- `history.v2.dpapi`：schema 2 的类型化历史由 DPAPI 加密。损坏或不支持的版本拒绝覆盖；普通流式增量不触发全量写盘，终态与关键操作保存，不新增周期性 checkpoint。
- `prompts.v2.json`：类型化提示词文档原子写入。

API Key 通过 `SecretString`/`Zeroizing<String>` 持有，Debug 固定脱敏；设置快照只暴露配置状态。服务商凭据只在调用所选服务商 HTTPS API 时使用。旧密钥不兼容或迁移。服务商非成功响应的 HTTP 错误只保留状态码与静态安全说明；响应正文在公共状态构造处被有限读取后丢弃，不进入 `ApiError`、重试日志、任务事件或 UI 回执，避免服务端回显 Authorization 中的 API Key；回归测试使用哨兵字符串确认 Display/Debug 不含响应正文。

源码已切换到上述文件和 Core/UI 类型化队列、历史、设置与任务事件；MCP JSON-RPC 与服务商 API 的 JSON 仍留在外部协议边界。2026-12-16 Windows CI run #46 已通过 224 个 Core 测试、17 个 UI 测试、严格 Clippy、Release 构建及 NSIS 安装器验收；真实窗口 GUI 全链路和真实服务商 Key 的 G2 仍需用户独立确认。

## 数据与隐私

详见 README「隐私与数据流」。转码在本机完成；转写会向所选 ASR 服务商发送音频和识别参数，规整会向所选服务商发送转写文本与提示词。API Key 用于 HTTPS 鉴权。新版的本地密钥与历史保护目标见上节，当前实现状态也见上节。

迁移分支的 MCP 默认关闭。启用后，受信任的本机客户端可以读取手工和 MCP 任务的记录及提示词，也可以触发计费请求，并在每次调用传入的路径与输出目录读写文件。应用不再配置工作区或默认输出目录，也不再做应用侧路径、链接、媒体头等安全校验，文件访问权限由 agent/调用方的权限管理负责；导出重名时自动改名不覆盖已有文件。导出文件为明文。详见 [MCP 使用说明](docs/mcp.md)。
