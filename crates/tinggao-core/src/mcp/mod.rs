//! `--mcp` 只做 stdio ↔ 本机管道转发。会话状态、开关和工具都在已有的桌面进程内。
mod pipe;
mod rpc;

use pipe::Endpoint;
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use crate::AppState;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};

const REQUEST_LIMIT: usize = 1024 * 1024;
const RESPONSE_LIMIT: usize = 32 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const PROXY_TIMEOUT: Duration = Duration::from_secs(75);
static LISTENING: AtomicBool = AtomicBool::new(false);

/// 仅表示监听器就绪；business::view 另行叠加当前开关。
pub fn status() -> bool {
    LISTENING.load(Ordering::Acquire)
}

pub(crate) fn settings_changed() { SETTINGS_CHANGED.notify_waiters(); }
static SETTINGS_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn start(handle: std::sync::Arc<AppState>) {
    // 不信任事件载荷；唤醒所有在途调用，再由业务仓库判断是否仍获授权。
    tokio::spawn(async move {
        let Ok(endpoint) = Endpoint::current() else { return };
        let slots = Arc::new(Semaphore::new(16));
        loop {
            if let Ok(mut server) = endpoint.listen(true) {
                LISTENING.store(true, Ordering::Release);
                while server.connect().await.is_ok() {
                    // 保持至少一个实例占用名称，不给其他进程替换监听器的窗口。
                    let Ok(next) = endpoint.listen(false) else { break };
                    let connected = std::mem::replace(&mut server, next);
                    if endpoint.verify_client(&connected).is_err() { continue; }
                    let Ok(permit) = slots.clone().try_acquire_owned() else { continue };
                    let handle = handle.clone();
                    tokio::spawn(async move {
                        let _slot = permit;
                        let _ = serve(handle, connected).await;
                    });
                }
                LISTENING.store(false, Ordering::Release);
            }
            sleep(Duration::from_secs(2)).await;
        }
    });
}

// 内部使用长度前缀，空回复表示通知已消费，不在 stdout 打印空行。
async fn send(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidData)?;
    stream.write_u32(len).await?;
    stream.write_all(bytes).await?;
    stream.flush().await
}

async fn receive(stream: &mut (impl AsyncRead + Unpin), max: usize) -> io::Result<Vec<u8>> {
    // 已认证的空闲客户端可长期等待；收到首字节后才启动帧超时。
    let mut prefix = [0; 4];
    stream.read_exact(&mut prefix[..1]).await?;
    timeout(IO_TIMEOUT, async {
        stream.read_exact(&mut prefix[1..]).await?;
        let len = u32::from_be_bytes(prefix) as usize;
        if len > max { return Err(io::ErrorKind::InvalidData.into()); }
        let mut data = vec![0; len];
        stream.read_exact(&mut data).await?;
        Ok(data)
    }).await?
}

async fn serve(handle: std::sync::Arc<AppState>, mut stream: NamedPipeServer) -> io::Result<()> {
    let cwd = timeout(IO_TIMEOUT, receive(&mut stream, 128 * 1024)).await??;
    let cwd = String::from_utf8(cwd).map_err(|_| io::ErrorKind::InvalidData)?;
    if !std::path::Path::new(&cwd).is_absolute() || cwd.contains('\0') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut session = rpc::Session::default();
    loop {
        let bytes = receive(&mut stream, REQUEST_LIMIT).await?;
        let request = serde_json::from_slice(&bytes).ok();
        let response = session.dispatch(&handle, request, &cwd).await;
        let bytes = match response {
            None => Vec::new(),
            Some(value) => {
                let bytes = serde_json::to_vec(&value)?;
                if bytes.len() > RESPONSE_LIMIT {
                    serde_json::to_vec(&rpc::error(&value["id"], -32005, "响应过大，请缩小查询范围"))?
                } else { bytes }
            }
        };
        timeout(IO_TIMEOUT, send(&mut stream, &bytes)).await??;
    }
}

async fn connect(cwd: &str) -> io::Result<NamedPipeClient> {
    let endpoint = Endpoint::current()?;
    let mut pipe = loop {
        match endpoint.open() {
            Err(e) if e.raw_os_error() == Some(231) => sleep(Duration::from_millis(30)).await, // ERROR_PIPE_BUSY
            result => break result?,
        }
    };
    send(&mut pipe, cwd.as_bytes()).await?;
    Ok(pipe)
}

async fn exchange(pipe: &mut NamedPipeClient, line: &[u8]) -> io::Result<Vec<u8>> {
    send(pipe, line).await?;
    receive(pipe, RESPONSE_LIMIT).await
}

fn transport_error(line: &[u8], code: i32, message: &str) -> Vec<u8> {
    let Ok(request) = serde_json::from_slice::<Value>(line) else {
        return rpc::error(&Value::Null, -32700, "JSON 解析失败").to_string().into_bytes();
    };
    if request.get("id").is_none() && request["method"].is_string() { return Vec::new(); }
    let id = request.get("id").filter(|v| rpc::valid_id(v)).unwrap_or(&Value::Null);
    rpc::error(id, code, message).to_string().into_bytes()
}

/// 不进入 Tauri，也不用 Tokio 的不可取消 stdin 线程（主进程退出时会阻塞 runtime 析构）。
pub fn stdio() -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let cwd = std::env::current_dir().ok().and_then(|p| p.into_os_string().into_string().ok());
    let mut pipe = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.by_ref().take((REQUEST_LIMIT + 2) as u64).read_until(b'\n', &mut line)? == 0 { return Ok(()); }
        if line.last() == Some(&b'\n') { line.pop(); }
        if line.last() == Some(&b'\r') { line.pop(); }
        if line.len() > REQUEST_LIMIT {
            writeln!(output, "{}", rpc::error(&Value::Null, -32005, "请求过大"))?;
            output.flush()?;
            return Ok(());
        }
        if line.iter().all(u8::is_ascii_whitespace) { continue; }
        let result = runtime.block_on(async {
            if pipe.is_none() {
                let cwd = cwd.as_deref().ok_or(io::ErrorKind::InvalidData)?;
                pipe = Some(timeout(Duration::from_secs(3), connect(cwd)).await??);
            }
            let stream = pipe.as_mut().ok_or(io::ErrorKind::NotConnected)?;
            timeout(PROXY_TIMEOUT, exchange(stream, &line)).await?
        });
        // 未知提交状态绝不重放请求；连接丢失后要求客户端重新握手。
        let (bytes, stop) = match result {
            Ok(bytes) => (bytes, false),
            Err(e) if e.kind() == io::ErrorKind::TimedOut =>
                (transport_error(&line, -32002, "连接超时，请核对任务状态"), true),
            Err(_) => (transport_error(&line, -32001, "无法连接或验证本机应用，请确认应用已启动"), true),
        };
        if !bytes.is_empty() {
            output.write_all(&bytes)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        if stop { return Ok(()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_frames_and_silent_notifications() {
        let (mut writer, mut reader) = tokio::io::duplex(64);
        send(&mut writer, b"abc").await.unwrap();
        send(&mut writer, b"").await.unwrap();
        writer.write_u32(u32::MAX).await.unwrap();
        assert_eq!(receive(&mut reader, 3).await.unwrap(), b"abc");
        assert!(receive(&mut reader, 3).await.unwrap().is_empty());
        assert!(receive(&mut reader, 3).await.is_err());
        assert!(transport_error(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, -32001, "offline").is_empty());
    }
}
