use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

use crate::cancel::CancelToken;

/// 等待限流时被取消
#[derive(Debug)]
pub struct PermitCancelled;

struct ConcurrencyState {
    active: usize,
    limit: usize,
}

struct ConcurrencyGate {
    state: Mutex<ConcurrencyState>,
    notify: Notify,
}

/// 并发许可；Drop 时归还并发槽并唤醒等待者。
pub struct Permit {
    gate: Arc<ConcurrencyGate>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        {
            let mut state = self.gate.state.lock().unwrap();
            state.active = state.active.saturating_sub(1);
        }
        self.gate.notify.notify_waiters();
    }
}

/// 速率控制器核心实现。
///
/// B-07：并发槽（可动态调整容量的 gate）与 RPM 记账拆分为两个独立入口——
/// - `acquire_permit`：只占并发槽，调用方持有到本次请求结束；
/// - `wait_rpm_slot`：滑动窗口 RPM 记账，必须在每次**真实请求**发出前调用，
///   修正原先「一个 permit 覆盖多次重试请求、实际 RPM 达配置 3-4 倍」的问题。
///
/// MiMo 与 Qwen Flash 各持有一个独立 `RateLimiter`，各自维护独立的并发槽和
/// 60 秒 RPM 窗口；应用不按 TPM 限流。
///
/// B-08：两个入口均可被 `CancelToken` 即时打断（排队 sleep 纳入 select）。
pub struct RateLimiter {
    gate: Arc<ConcurrencyGate>,
    request_times: Mutex<VecDeque<std::time::Instant>>,
    rpm_limit: AtomicUsize,
}

impl RateLimiter {
    pub fn set_rpm(&self, rpm: usize) {
        self.rpm_limit.store(rpm.max(1), Ordering::Relaxed);
    }

    /// 动态调整并发上限；调高时立即唤醒等待者，调低时不打断已持有许可的请求，
    /// 后续请求需等活跃数降到新上限以下。
    pub fn set_concurrency(&self, concurrency: usize) {
        {
            let mut state = self.gate.state.lock().unwrap();
            state.limit = concurrency.max(1);
        }
        self.gate.notify.notify_waiters();
    }

    pub fn new(max_concurrent: usize, rpm_limit: usize) -> Self {
        Self {
            gate: Arc::new(ConcurrencyGate {
                state: Mutex::new(ConcurrencyState {
                    active: 0,
                    limit: max_concurrent.max(1),
                }),
                notify: Notify::new(),
            }),
            request_times: Mutex::new(VecDeque::new()),
            rpm_limit: AtomicUsize::new(rpm_limit),
        }
    }

    /// 获取并发许可，返回 permit（调用方持有直到请求完成）。
    /// 等待期间响应取消；许可由 gate 动态管理，可在运行中调整并发上限。
    pub async fn acquire_permit(
        &self,
        cancel: &CancelToken,
    ) -> Result<Permit, PermitCancelled> {
        loop {
            let notified = self.gate.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self.gate.state.lock().unwrap();
                if state.active < state.limit {
                    state.active += 1;
                    return Ok(Permit { gate: self.gate.clone() });
                }
            }
            tokio::select! {
                _ = &mut notified => {}
                _ = cancel.cancelled() => return Err(PermitCancelled),
            }
        }
    }

    /// RPM 滑动窗口记账：窗口内请求数达到上限时等待最旧记录过期，
    /// 获得名额后**立即记账**（记账点即真实请求发出前）。
    /// 等待期间响应取消。
    pub async fn wait_rpm_slot(&self, cancel: &CancelToken) -> Result<(), PermitCancelled> {
        loop {
            let wait_duration = {
                let mut times = self.request_times.lock().unwrap();
                let now = std::time::Instant::now();
                let one_minute = std::time::Duration::from_secs(60);

                while let Some(&front) = times.front() {
                    if now.duration_since(front) > one_minute {
                        times.pop_front();
                    } else {
                        break;
                    }
                }

                if times.len() < self.rpm_limit.load(Ordering::Relaxed) {
                    times.push_back(now);
                    None
                } else {
                    times.front().map(|oldest| {
                        one_minute
                            .checked_sub(now.duration_since(*oldest))
                            .unwrap_or(std::time::Duration::from_millis(100))
                    })
                }
            };

            match wait_duration {
                None => return Ok(()),
                Some(duration) => {
                    tokio::select! {
                        _ = tokio::time::sleep(duration) => {}
                        _ = cancel.cancelled() => return Err(PermitCancelled),
                    }
                }
            }
        }
    }
}

/// ASR 速率控制器；MiMo 与 Qwen Flash 各持有独立实例，分别维护并发槽与 RPM 窗口。
pub struct AsrRateLimiter(pub RateLimiter);

/// Chat 速率控制器（Pro 系列 100 RPM，留 10% 余量 → 90 RPM，3 并发）
pub struct ChatRateLimiter(pub RateLimiter);

pub fn create_mimo_asr_limiter() -> AsrRateLimiter {
    AsrRateLimiter(RateLimiter::new(
        crate::constants::MIMO_ASR_MAX_CONCURRENT,
        crate::constants::MIMO_ASR_RPM_LIMIT,
    ))
}

pub fn create_qwen_asr_limiter() -> AsrRateLimiter {
    AsrRateLimiter(RateLimiter::new(
        crate::constants::QWEN_ASR_DEFAULT_CONCURRENT,
        crate::constants::QWEN_ASR_RPM_LIMIT,
    ))
}

pub fn create_chat_limiter() -> ChatRateLimiter {
    ChatRateLimiter(RateLimiter::new(
        crate::constants::CHAT_MAX_CONCURRENT,
        crate::constants::CHAT_RPM_LIMIT,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn acquire_permit_returns_and_releases() {
        let limiter = RateLimiter::new(1, 90);
        let token = CancelToken::new();
        let permit = limiter
            .acquire_permit(&token)
            .await
            .expect("首次获取应成功");
        drop(permit);
        let permit = limiter
            .acquire_permit(&token)
            .await
            .expect("释放后应可再次获取");
        drop(permit);
    }

    #[tokio::test]
    async fn acquire_permit_interrupted_by_cancel() {
        let limiter = RateLimiter::new(1, 90);
        let token = CancelToken::new();
        let hold = limiter.acquire_permit(&token).await.expect("占满并发槽");
        let t2 = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            t2.cancel();
        });
        let start = std::time::Instant::now();
        let r = limiter.acquire_permit(&token).await;
        assert!(r.is_err(), "排队中的 permit 应被取消打断");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        drop(hold);
    }

    #[tokio::test]
    async fn rpm_slot_blocks_when_limit_reached_and_cancel_interrupts() {
        // rpm=2：前两次立即通过并记账，第三次需等待约 60s，用取消打断验证
        let limiter = RateLimiter::new(8, 2);
        let token = CancelToken::new();
        limiter.wait_rpm_slot(&token).await.expect("第 1 次应通过");
        limiter.wait_rpm_slot(&token).await.expect("第 2 次应通过");
        let t2 = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            t2.cancel();
        });
        let start = std::time::Instant::now();
        let r = limiter.wait_rpm_slot(&token).await;
        assert!(r.is_err(), "RPM 排队应被取消打断");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[tokio::test]
    async fn set_concurrency_widens_and_narrows_gate() {
        let limiter = Arc::new(RateLimiter::new(1, 90));
        let token = CancelToken::new();
        let first = limiter.acquire_permit(&token).await.expect("占满并发槽");
        let waiting_limiter = limiter.clone();
        let waiting_token = CancelToken::new();
        let waiter = tokio::spawn(async move {
            let _permit = waiting_limiter.acquire_permit(&waiting_token).await?;
            Ok::<(), PermitCancelled>(())
        });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!waiter.is_finished(), "并发槽已满时应等待");
        limiter.set_concurrency(2);
        let joined = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("调高并发上限应唤醒等待者")
            .expect("等待任务不应 panic");
        assert!(joined.is_ok(), "调高并发上限后应获得许可");

        let second = limiter.acquire_permit(&token).await.expect("上限为 2 时第二个许可应成功");
        let waiting_limiter = limiter.clone();
        let waiting_token = CancelToken::new();
        let waiter = tokio::spawn(async move {
            let _permit = waiting_limiter.acquire_permit(&waiting_token).await?;
            Ok::<(), PermitCancelled>(())
        });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        limiter.set_concurrency(1);
        drop(first);
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!waiter.is_finished(), "调低并发上限后活跃数仍达到新上限，应继续等待");
        drop(second);
        let joined = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("活跃数降到新上限以下应唤醒等待者")
            .expect("等待任务不应 panic");
        assert!(joined.is_ok());
    }

    #[tokio::test]
    async fn independent_asr_limiters_keep_separate_rpm_windows() {
        let mimo = RateLimiter::new(8, 1);
        let qwen = RateLimiter::new(16, 1);
        let token = CancelToken::new();
        mimo.wait_rpm_slot(&token).await.expect("MiMo 首次请求应通过");
        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            qwen.wait_rpm_slot(&token),
        )
        .await
        .expect("Qwen 不应共享 MiMo 的 RPM 窗口")
        .expect("未取消");
    }

    #[tokio::test]
    async fn rpm_accounting_counts_each_request() {
        // rpm=3：连续记账 3 次后窗口已满，第 4 次必然进入等待分支
        let limiter = RateLimiter::new(8, 3);
        let token = CancelToken::new();
        for _ in 0..3 {
            limiter.wait_rpm_slot(&token).await.expect("窗口内应通过");
        }
        let times = limiter.request_times.lock().unwrap();
        assert_eq!(times.len(), 3, "每次真实请求都应独立记账");
    }
}
