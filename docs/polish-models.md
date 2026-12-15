# 转写后润色：百炼模型选择

截至 2026-12-14（2026-12-15 按千问AI平台文档固定官方地址），**仅依据官方资料分析，未调用真实模型，未做润色质量、时延或费用实测**。这里的润色指对已有转写文本补标点、分段、消除口头重复，保留事实与说话人，不是重新识别音频。

## 应用默认值与账号

新配置默认选「阿里云百炼」的 `qwen3.8-flash`。已有有效选择继续使用原服务商和模型；MiMo 转写与规整、DeepSeek 直连及自定义服务商的账号不变。百炼规整使用与 Qwen 转写相同的百炼账号，不要求先用 Qwen 转写，也不使用 MiMo 或 DeepSeek 直连密钥。缺少百炼配置时需补齐账号或改选其他服务商，不自动把原文转发给别家。

按[千问AI平台 OpenAI 兼容 Chat 接口](https://platform.qianwenai.com/docs/developer-guides/text-generation/quickstart)使用 `POST https://maas.qianwenaiapi.com/compatible-mode/v1/chat/completions`，仅传文本消息。官方地址固定，无需填写地域、Workspace 或 Base URL，API Key 决定业务空间。Qwen3.8 Flash [默认开启思考](https://help.aliyun.com/zh/model-studio/deep-thinking)，规整请求在 HTTP JSON 顶层显式传 `enable_thinking: false` 和 `stream: true`。流式正文来自 `choices[0].delta.content`，不拼接 `reasoning_content`。

## 三款 Qwen Flash 是否适合润色

三者之中仅接入 Qwen3.8-Flash，另两款仅作选型对照。模型页均列出 1,000,000 token 上下文；长稿规整通常需要接近原文长度的输出，因此还要看单次输出上限。以下为北京地域普通文本调用、输入不超过 128K token 时的标价，单位为元/百万 token，按输入、输出分别计费，不计缓存、批量或优惠。其他长度和地域请查各模型页。

| 模型与官方来源 | 输入 / 输出单价 | 非思考最大输出（token） | 适用性判断（非实测） |
| --- | ---: | ---: | --- |
| [Qwen3.8-Flash](https://help.aliyun.com/zh/model-studio/qwen3-8-flash) | 0.8 / 2.7 | 131,072 | 官方强调长文档、复杂对话与响应速度。三者中输出上限最高，长访谈或多轮会议优先试它，减少分段接缝处的漏句与重复风险。 |
| [Qwen3.6-Flash](https://help.aliyun.com/zh/model-studio/qwen3-6-flash) | 1.2 / 7.2 | 65,536 | 官方重点是编程、数学推理及视觉能力。可用含代码、公式的技术会议稿做对照；这些优势不能证明普通口述稿更忠实，当前价档的输出成本也最高。 |
| [Qwen3.5-Flash](https://help.aliyun.com/zh/model-studio/qwen3-5-flash) | 0.2 / 2 | 65,536 | 官方强调推理效率。短稿补标点、去重复可优先用它做低成本基线；长稿需先估算输出量，不能只看上下文窗口。 |

例如同样输入 10,000、输出 9,000 token，按上表推算三者分别为 0.0323、0.0768、0.0200 元。这是相同 token 数下的算例，不是实际账单或效果排名。

上述官方模型页没有提供同一批中文转写稿的保真度对比。若后续试用，应固定转写稿和提示词，先检查姓名、数字、否定词、说话人及自我纠正是否保留，再比较漏句、擅自补写、标点、分段、耗时和实际用量。比如“不是周三，改到周四”不能改成“周三或周四”。
