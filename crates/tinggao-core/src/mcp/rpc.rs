use serde_json::{json, Value};
use std::time::Duration;
use crate::AppState;
use tokio::time::timeout;

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
// 覆盖队列与导出操作的 UI 往返，仍短于代理超时。
const CALL_TIMEOUT: Duration = Duration::from_secs(55);
// 小对象同时保留 structuredContent 兼容旧客户端；大结果只返回一份 JSON 文本，避免响应接近翻倍。
const STRUCTURED_CONTENT_LIMIT: usize = 64 * 1024;

pub(super) fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

pub(super) fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

#[derive(Default, PartialEq)]
pub(super) enum Session {
    #[default]
    New,
    Initializing,
    Ready,
}

fn enabled(handle: &std::sync::Arc<AppState>) -> bool {
    crate::business::load(handle).is_ok_and(|s| s.mcp_enabled)
}

fn success(id: &Value, result: Value) -> Value {
    let mut response = json!({"jsonrpc":"2.0", "id":id});
    response["result"] = result;
    response
}

fn tool_result(id: &Value, value: Value, failed: bool) -> Value {
    let text = match &value { Value::String(s) => s.clone(), _ => value.to_string() };
    let structured = (!failed && value.is_object() && text.len() <= STRUCTURED_CONTENT_LIMIT).then_some(value);
    let mut result = json!({"content":[{"type":"text", "text":text}], "isError":failed});
    if let Some(value) = structured { result["structuredContent"] = value; }
    success(id, result)
}

impl Session {
    pub(super) async fn dispatch(&mut self, handle: &std::sync::Arc<AppState>, request: Option<Value>, cwd: &str) -> Option<Value> {
        let mut audit = Audit::default();
        let response = match request {
            None => Some(error(&Value::Null, -32700, "JSON 解析失败")),
            Some(req) => self.route(req, enabled(handle), &mut audit, |name: String, args: Value| async move {
                let work = crate::tools::call(handle.clone(), &name, args, cwd);
                tokio::pin!(work);
                loop {
                    tokio::select! {
                        biased;
                        _ = super::SETTINGS_CHANGED.notified() => {
                            if !enabled(handle) { return None; }
                        }
                        // 停用时丢弃等待者和业务数据，不撤销已提交的任务。
                        result = &mut work => return enabled(handle).then_some(result),
                    }
                }
            }).await,
        };
        audit.write(response.as_ref());
        response
    }

    async fn route<F, Fut>(&mut self, mut req: Value, allowed: bool, audit: &mut Audit, call: F) -> Option<Value>
    where F: FnOnce(String, Value) -> Fut,
          Fut: std::future::Future<Output = Option<Result<Value, String>>>,
    {
        if req["jsonrpc"] != "2.0" || !req["method"].is_string() || req.get("id").is_some_and(|id| !valid_id(id)) {
            return Some(error(&Value::Null, -32600, "无效 JSON-RPC 请求"));
        }
        let params = req.as_object_mut()?.remove("params").unwrap_or_else(|| json!({}));
        let method = req["method"].as_str()?;
        audit.method = match method {
            "initialize" | "notifications/initialized" | "notifications/cancelled" | "ping" | "tools/list" | "tools/call" => method.into(),
            _ => "unknown".into(),
        };
        if !allowed {
            *self = Self::New;
            audit.denied = true;
            return req.get("id").map(|id| error(id, -32003, "MCP 已禁用或设置不可用"));
        }
        let Some(id) = req.get("id") else {
            // 通知没有回复，尤其不能以省略 ID 的方式执行工具。
            if method == "notifications/initialized" && *self == Self::Initializing && params.is_object() {
                *self = Self::Ready;
            }
            return None;
        };
        let invalid = || error(id, -32602, "参数无效");
        if !params.is_object() { return Some(invalid()); }
        Some(match method {
            "ping" => success(id, json!({})),
            "initialize" if *self != Self::New => error(id, -32600, "会话已经初始化"),
            "initialize" => {
                let Some(version) = params["protocolVersion"].as_str() else { return Some(invalid()) };
                if !params["capabilities"].is_object() || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string() { return Some(invalid()); }
                let version = if VERSIONS.contains(&version) { version } else { VERSIONS[0] };
                *self = Self::Initializing;
                success(id, json!({"protocolVersion": version, "capabilities":{"tools":{"listChanged":false}},
                    "serverInfo":{"name":"TingGao", "version":env!("CARGO_PKG_VERSION")}}))
            }
            _ if *self != Self::Ready => error(id, -32000, "请先完成 MCP 初始化"),
            "tools/list" => success(id, json!({"tools":crate::tools::list()})),
            "tools/call" => {
                let Some(name) = params["name"].as_str() else { return Some(invalid()) };
                let tools = crate::tools::list();
                if !tools.as_array().is_some_and(|items| items.iter().any(|tool| tool["name"] == name)) {
                    return Some(error(id, -32602, "未知工具"));
                }
                audit.method = name.into(); // 仅来自服务端目录，不原样记录未知方法或名称
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if !args.is_object() { return Some(invalid()); }
                audit.arguments(&args);
                match timeout(CALL_TIMEOUT, call(name.into(), args)).await {
                    Err(_) => error(id, -32002, "工具调用超时，请先查询任务状态"),
                    Ok(None) => {
                        *self = Self::New;
                        error(id, -32003, "MCP 已禁用或设置不可用")
                    }
                    Ok(Some(Err(message))) => tool_result(id, Value::String(message), true),
                    Ok(Some(Ok(value))) => {
                        if name == "submit" { audit.tasks(&value); }
                        tool_result(id, value, false)
                    }
                }
            }
            _ => error(id, -32601, "方法不存在"),
        })
    }
}

// 审计不保存 JSON-RPC ID、路径、原始请求/响应、任意键名或错误文本。
#[derive(Default)]
struct Audit {
    method: String,
    ids: Vec<String>,
    fields: Vec<&'static str>,
    denied: bool,
}

fn task_id(s: &str) -> bool {
    if let Some((time, seq)) = s.strip_prefix("mcp-").and_then(|id| id.split_once('-')) {
        return (15..=18).contains(&time.len()) && time.bytes().all(|b| b.is_ascii_digit())
            && (1..=20).contains(&seq.len()) && seq.bytes().all(|b| b.is_ascii_digit());
    }
    s.len() == 36 && s.bytes().enumerate().all(|(i,b)| match i {
        8 | 13 | 18 | 23 => b == b'-', _ => b.is_ascii_hexdigit(),
    })
}

impl Audit {
    fn tasks(&mut self, value: &Value) {
        for item in value.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(value)).iter().take(crate::constants::MAX_IMPORT_BATCH) {
            if let Some(id) = item["id"].as_str().filter(|s| task_id(s)) {
                if !self.ids.iter().any(|v| v == id) { self.ids.push(id.into()); }
            }
        }
    }

    fn arguments(&mut self, args: &Value) {
        match self.method.as_str() {
            "task" | "records" | "export" | "open_output" | "polish" | "cancel_polish" => self.tasks(args),
            "configure" | "set_key" => {
                for key in ["provider", "mimo_provider", "qwen", "mimo_concurrency", "mimo_rpm", "qwen_concurrency", "qwen_rpm", "slice_seconds", "polish"] {
                    if args.get(key).is_some() { self.fields.push(key); }
                }
                for key in ["speaker_diarization_enabled", "keep_dialect", "vocabulary", "vocabulary_id", "context"] {
                    if args["qwen"].get(key).is_some() { self.fields.push(key); }
                }
                for key in ["provider", "model"] {
                    if args["polish"].get(key).is_some() { self.fields.push(key); }
                }
            }
            _ => {}
        }
    }

    fn record(&self, response: Option<&Value>) -> Value {
        let result = match response {
            _ if self.denied => "disabled",
            None => "notification",
            Some(v) if v["error"]["code"] == -32002 => "timeout",
            Some(v) if v["error"]["code"] == -32003 => "disabled",
            Some(v) if v.get("error").is_some() || v["result"]["isError"] == true => "error",
            Some(_) => "ok",
        };
        json!({"time":crate::log::utc_timestamp(), "method":self.method, "task_ids":self.ids,
            "settings_fields":self.fields, "result":result})
    }

    fn write(&self, response: Option<&Value>) {
        crate::log::log("MCP", &self.record(response).to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn no_tool(_: String, _: Value) -> Option<Result<Value, String>> {
        panic!("请求不应触达业务工具")
    }

    fn request(method: &str, params: Value) -> Value {
        json!({"jsonrpc":"2.0", "method":method, "params":params, "id":"test"})
    }

    #[tokio::test]
    async fn handshake_and_revocation() {
        let mut state = Session::default();
        let mut audit = Audit::default();
        let list = request("tools/list", json!({}));
        let init = request("initialize", json!({"protocolVersion":"2025-06-18", "capabilities":{},
            "clientInfo":{"name":"test","version":"1"}}));
        let reply = state.route(init, true, &mut audit, no_tool).await.unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(state.route(list.clone(), true, &mut audit, no_tool).await.unwrap()["error"]["code"], -32000);
        let notification = json!({"jsonrpc":"2.0", "method":"notifications/initialized"});
        assert!(state.route(notification, true, &mut audit, no_tool).await.is_none());
        let reply = state.route(list.clone(), true, &mut audit, no_tool).await.unwrap();
        assert_eq!(reply["result"]["tools"], crate::tools::list());
        let call = request("tools/call", json!({"name":"queue"}));
        assert_eq!(state.route(call, false, &mut audit, no_tool).await.unwrap()["error"]["code"], -32003);
        assert_eq!(state.route(list, true, &mut audit, no_tool).await.unwrap()["error"]["code"], -32000);
    }

    #[tokio::test(start_paused = true)]
    async fn tool_results_errors_and_deadline() {
        let mut state = Session::Ready;
        let mut audit = Audit::default();
        let call = request("tools/call", json!({"name":"queue"}));
        let response = state.route(call.clone(), true, &mut audit, |name, args| async move {
            assert_eq!(name, "queue");
            assert_eq!(args, json!({}));
            Some(Ok(json!({"queued": 3})))
        }).await.unwrap();
        assert_eq!(response["result"]["structuredContent"]["queued"], 3);
        let response = state.route(call.clone(), true, &mut audit, |_, _| async { Some(Err("公开错误".into())) }).await.unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(response["result"]["content"][0]["text"], "公开错误");
        let response = state.route(call, true, &mut audit, |_, _| std::future::pending()).await.unwrap();
        assert_eq!(response["error"]["code"], -32002);
        assert_eq!(response["id"], "test");
    }

    #[test]
    fn large_object_results_are_not_duplicated() {
        let value = json!({"text": "x".repeat(100_000), "polished_text": "y".repeat(100_000)});
        let response = tool_result(&json!("large"), value, false);
        assert!(response["result"].get("structuredContent").is_none());
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["text"].as_str().unwrap().len(), 100_000);
        assert_eq!(parsed["polished_text"].as_str().unwrap().len(), 100_000);
        let encoded = serde_json::to_vec(&response).unwrap();
        assert!(encoded.len() < 230_000, "大结果仍被重复承载: {} 字节", encoded.len());
        let small = tool_result(&json!("small"), json!({"ok": true}), false);
        assert_eq!(small["result"]["structuredContent"]["ok"], true);
        let listed = tool_result(&json!("list"), json!([{"id": "a"}]), false);
        assert!(listed["result"].get("structuredContent").is_none());
    }

    #[tokio::test]
    async fn audit_is_closed_to_user_text() {
        let mut state = Session::Ready;
        let mut audit = Audit::default();
        let bad = request("tools/call", json!({"name":"secret"}));
        let reply = state.route(bad, true, &mut audit, no_tool).await.unwrap();
        assert_eq!(reply["error"]["code"], -32602);
        assert!(!audit.record(Some(&reply)).to_string().contains("secret"));
        let call = request("tools/call", json!({"name":"configure", "arguments":{
            "qwen":{"context":[{"user":"secret"}], "base_url":"https://secret.example", "region":"cn-beijing", "workspace_id":"secret", "secret":"secret"}, "id":"secret"}}));
        let reply = state.route(call, true, &mut audit, |_, _| async { Some(Err("secret".into())) }).await.unwrap();
        let record = audit.record(Some(&reply));
        assert_eq!(record["settings_fields"], json!(["qwen", "context"]));
        assert!(!record.to_string().contains("secret"));
        assert!(!record.to_string().contains("base_url"));
        assert!(task_id("mcp-1797270000000000-1"));
        assert!(task_id("01234567-89ab-4def-8123-456789abcdef"));
        assert!(!task_id("mcp-secret-1"));
    }
}
