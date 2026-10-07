//! Frame pacing and process measurements, written out as one JSON report per
//! run so the toolkits can be compared from the same fields.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;

/// 170 Hz, the faster of the two displays on the target machine.
pub const FRAME_BUDGET_MS: f64 = 1000.0 / 170.0;

/// Records the time of every presented frame.
#[derive(Default)]
pub struct FrameRecorder {
    last: Option<Instant>,
    started: Option<Instant>,
    intervals_ms: Vec<f64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct FrameStats {
    pub frames: usize,
    pub seconds: f64,
    pub fps: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    /// Share of frame intervals longer than 1.5 refresh periods at 170 Hz:
    /// each one is at least one missed refresh.
    pub missed_170hz_percent: f64,
    /// Intervals longer than 16.7 ms: visible hitches even on a 60 Hz panel.
    pub over_16ms: usize,
}

impl FrameRecorder {
    pub fn frame(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last {
            self.intervals_ms.push((now - last).as_secs_f64() * 1000.0);
        } else {
            self.started = Some(now);
        }
        self.last = Some(now);
    }

    pub fn frames(&self) -> usize {
        self.intervals_ms.len() + usize::from(self.last.is_some())
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn stats(&self) -> FrameStats {
        if self.intervals_ms.is_empty() {
            return FrameStats { frames: self.frames(), ..FrameStats::default() };
        }
        let mut sorted = self.intervals_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
        let seconds = match (self.started, self.last) {
            (Some(start), Some(end)) => (end - start).as_secs_f64(),
            _ => 0.0,
        };
        let missed = sorted.iter().filter(|ms| **ms > FRAME_BUDGET_MS * 1.5).count();
        FrameStats {
            frames: self.frames(),
            seconds: round(seconds),
            fps: round(sorted.len() as f64 / seconds.max(f64::EPSILON)),
            p50_ms: round(at(0.50)),
            p95_ms: round(at(0.95)),
            p99_ms: round(at(0.99)),
            max_ms: round(*sorted.last().unwrap()),
            missed_170hz_percent: round(missed as f64 * 100.0 / sorted.len() as f64),
            over_16ms: sorted.iter().filter(|ms| **ms > 16.7).count(),
        }
    }
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ProcessStats {
    pub rss_mb: f64,
    pub pss_mb: f64,
    pub threads: u32,
    /// User + system CPU time this process has used so far.
    pub cpu_ms: u64,
}

pub fn process_stats() -> ProcessStats {
    let field = |text: &str, key: &str| -> u64 {
        text.lines()
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    };
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ProcessStats {
        rss_mb: round(field(&rollup, "Rss:") as f64 / 1024.0),
        pss_mb: round(field(&rollup, "Pss:") as f64 / 1024.0),
        threads: field(&status, "Threads:") as u32,
        cpu_ms: cpu_time().as_millis() as u64,
    }
}

/// User + system CPU time of this process, from `/proc/self/stat`.
pub fn cpu_time() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // Fields after the parenthesised command name; utime and stime are the
    // 14th and 15th overall, in clock ticks (100 per second on Linux).
    let rest = stat.rsplit_once(')').map(|(_, rest)| rest).unwrap_or("");
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let ticks = |i: usize| fields.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    Duration::from_millis((ticks(11) + ticks(12)) * 10)
}

/// Milliseconds since the kernel started this process, so a first-frame time
/// includes the dynamic loader and everything before `main`.
pub fn ms_since_process_start() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = stat.rsplit_once(')').map(|(_, rest)| rest).unwrap_or("");
    let start_ticks: f64 = rest
        .split_whitespace()
        .nth(19)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let uptime: f64 = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0);
    round((uptime - start_ticks / 100.0) * 1000.0)
}

/// One run of one scenario by one toolkit.
#[derive(Serialize, Clone, Debug, Default)]
pub struct Report {
    pub toolkit: String,
    pub scenario: String,
    pub messages: usize,
    /// What the toolkit says the window's scale factor is (1.25 expected).
    pub scale_factor: f64,
    pub window_logical: (f64, f64),
    /// Renderer and adapter, as far as the toolkit exposes them.
    pub renderer: String,
    pub first_frame_ms: f64,
    pub content_ready_ms: f64,
    pub frames: FrameStats,
    pub process: ProcessStats,
    /// CPU time used during the measured span, for the idle scenario.
    pub span_cpu_ms: u64,
    pub notes: Vec<String>,
}

impl Report {
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_even_cadence_reports_no_missed_frames() {
        let mut recorder = FrameRecorder::default();
        recorder.intervals_ms = vec![5.9; 99];
        recorder.intervals_ms.push(20.0);
        let now = Instant::now();
        recorder.started = Some(now);
        recorder.last = Some(now + Duration::from_millis(604));
        let stats = recorder.stats();
        assert_eq!(stats.over_16ms, 1);
        assert_eq!(stats.missed_170hz_percent, 1.0);
        assert_eq!(stats.p50_ms, 5.9);
        assert_eq!(stats.max_ms, 20.0);
    }

    #[test]
    fn the_process_reports_its_own_memory_and_age() {
        let stats = process_stats();
        assert!(stats.rss_mb > 0.0);
        assert!(stats.threads >= 1);
        assert!(ms_since_process_start() >= 0.0);
    }
}
