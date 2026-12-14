use std::time::{Duration, Instant};
use windows_sys::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

pub const PERIOD: Duration = Duration::from_millis(50);
pub const LIMIT: usize = 50_000;
const CHUNK: usize = 100;
const SAMPLE: &str = "今天的会议讨论了实时语音转写和中英文混排的显示效果随后大家一起核对每段录音的识别结果并记录需要再次确认的细节";

#[derive(Default, Clone, Copy)]
struct Memory {
    working: usize,
    peak: usize,
    private: usize,
}

fn memory() -> std::io::Result<Memory> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size,
        ..Default::default()
    };
    // The EX layout has the base counters as a prefix. The pseudo-handle is borrowed.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            std::ptr::from_mut(&mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Memory {
        working: counters.WorkingSetSize,
        peak: counters.PeakWorkingSetSize,
        private: counters.PrivateUsage,
    })
}

#[derive(Default)]
struct Samples(Vec<u64>);

impl Samples {
    fn add(&mut self, d: Duration) {
        self.0.push(d.as_micros() as u64);
    }

    fn report(&mut self, name: &str) {
        self.0.sort_unstable();
        let n = self.0.len();
        if n == 0 {
            return;
        }
        let p = |pct: usize| self.0[(n * pct).div_ceil(100) - 1] as f64 / 1000.0;
        println!(
            "{name}_ms n={n} p50={:.3} p95={:.3} p99={:.3} max={:.3} over_16_67={} over_50={}",
            p(50),
            p(95),
            p(99),
            p(100),
            self.0.iter().filter(|&&v| v > 16667).count(),
            self.0.iter().filter(|&&v| v > 50000).count()
        );
    }
}

pub struct Run {
    start: Instant,
    last: Instant,
    last_chunk: Instant,
    initial: Memory,
    peak_private: usize,
    frame: Samples,
    ui: Samples,
    cpu: Samples,
    arrivals: Samples,
    pub count: usize,
    pub max_visible: usize,
    pub working_mib: f64,
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / 1_048_576.0
}

impl Run {
    pub fn new(now: Instant) -> std::io::Result<Self> {
        let initial = memory()?;
        Ok(Self {
            start: now,
            last: now,
            last_chunk: now,
            initial,
            peak_private: initial.private,
            frame: Samples::default(),
            ui: Samples::default(),
            cpu: Samples::default(),
            arrivals: Samples::default(),
            count: 0,
            max_visible: 0,
            working_mib: mib(initial.working),
        })
    }

    pub fn tick(
        &mut self,
        now: Instant,
        cpu_seconds: Option<f32>,
    ) -> std::io::Result<Option<String>> {
        if now > self.last {
            self.frame.add(now - self.last);
            if let Some(cpu) = cpu_seconds {
                self.cpu.add(Duration::from_secs_f32(cpu));
            }
        }
        self.last = now;
        let m = memory()?;
        self.working_mib = mib(m.working);
        self.peak_private = self.peak_private.max(m.private);
        // One chunk per frame at most. Use absolute deadlines to avoid accumulating vsync drift.
        let next = self.start + PERIOD * (self.count / CHUNK + 1) as u32;
        if self.count == LIMIT || now < next {
            return Ok(None);
        }
        self.arrivals.add(now - self.last_chunk);
        self.last_chunk = now;
        let mut chars = SAMPLE
            .chars()
            .cycle()
            .skip(self.count % SAMPLE.chars().count());
        let mut take = |n| chars.by_ref().take(n).collect::<String>();
        let number = self.count / CHUNK + 1;
        let chunk = format!(
            "### {number}. {}\n\n**{}** · *{}* `ASR`\n\n> {}\n\n- {}\n- {}\n\n\
             | ID | Notes |\n|---|---|\n| {number} | {} |\n\n\
             ```rust\nlet item = {number};\n```\n",
            take(8),
            take(8),
            take(8),
            take(16),
            take(10),
            take(10),
            take(40)
        );
        debug_assert_eq!(
            chunk
                .chars()
                .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
                .count(),
            CHUNK
        );

        self.count += CHUNK;
        Ok(Some(chunk))
    }

    pub fn rendered(&mut self, elapsed: Duration, visible: usize) {
        self.ui.add(elapsed);
        self.max_visible = self.max_visible.max(visible);
    }

    pub fn finish(&mut self, blocks: usize) -> std::io::Result<()> {
        let m = memory()?;
        println!(
            "stress chars={} blocks={blocks} max_visible={} elapsed_ms={} period_ms={}",
            self.count,
            self.max_visible,
            (self.last_chunk - self.start).as_millis(),
            PERIOD.as_millis()
        );
        self.frame.report("frame_interval");
        self.ui.report("ui");
        self.cpu.report("eframe_cpu");
        self.arrivals.report("chunk_interval");
        println!(
            "MiB working_start={:.2} working_end={:.2} process_peak_working={:.2} private_start={:.2} private_end={:.2} sampled_peak_private={:.2}",
            mib(self.initial.working),
            mib(m.working),
            mib(m.peak),
            mib(self.initial.private),
            mib(m.private),
            mib(self.peak_private.max(m.private))
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_chinese_count_and_deadlines() {
        let start = Instant::now();
        let mut run = Run::new(start).unwrap();
        assert!(run.tick(start, None).unwrap().is_none());
        let mut text = String::new();
        for step in 1..=500 {
            text.push_str(&run.tick(start + PERIOD * step, None).unwrap().unwrap());
        }
        assert!(run.tick(start + PERIOD * 501, None).unwrap().is_none());
        assert_eq!(
            text.chars()
                .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
                .count(),
            LIMIT
        );
        assert_eq!(text.matches("```rust").count(), 500);
        assert_eq!(run.arrivals.0, vec![50_000; 500]);
    }
}
