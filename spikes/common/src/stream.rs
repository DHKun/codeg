//! A stand-in for an agent's streamed reply.
//!
//! The chunks are produced on a tokio thread and handed to a callback, which
//! is the shape the core's events will have for the native shell: many small
//! deliveries from a thread that is not the UI thread. Each prototype has to
//! get them onto its UI thread and coalesce them, which is part of what is
//! being compared.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub enum StreamEvent {
    Chunk(String),
    Done,
}

pub struct StreamHandle {
    stop: Arc<AtomicBool>,
}

impl StreamHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Emit `text` at about `chars_per_sec`, a few characters at a time.
///
/// At the default 5 ms tick that is 200 deliveries a second, more than any
/// display refreshes, so a prototype that redraws per delivery shows it.
pub fn spawn(
    text: String,
    chars_per_sec: u32,
    mut sink: impl FnMut(StreamEvent) + Send + 'static,
) -> StreamHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    std::thread::Builder::new()
        .name("stream-sim".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("tokio runtime for the stream simulator");
            runtime.block_on(async move {
                const TICK: Duration = Duration::from_millis(5);
                let per_tick = chars_per_sec as f32 * TICK.as_secs_f32();
                let mut owed = 0.0f32;
                let mut chars = text.chars().peekable();
                let mut ticker = tokio::time::interval(TICK);
                while chars.peek().is_some() && !stopped.load(Ordering::Relaxed) {
                    ticker.tick().await;
                    owed += per_tick;
                    let take = owed.floor() as usize;
                    if take == 0 {
                        continue;
                    }
                    owed -= take as f32;
                    let chunk: String = chars.by_ref().take(take).collect();
                    sink(StreamEvent::Chunk(chunk));
                }
                sink(StreamEvent::Done);
            });
        })
        .expect("spawn the stream simulator thread");
    StreamHandle { stop }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_whole_text_arrives_in_order_then_done() {
        let text = "流式输出 streaming 🚀 ".repeat(20);
        let (tx, rx) = mpsc::channel();
        let _handle = spawn(text.clone(), 4000, move |event| {
            let _ = tx.send(event);
        });
        let mut got = String::new();
        let mut chunks = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("stream stalled") {
                StreamEvent::Chunk(chunk) => {
                    got.push_str(&chunk);
                    chunks += 1;
                }
                StreamEvent::Done => break,
            }
        }
        assert_eq!(got, text);
        assert!(chunks > 10, "expected many small chunks, got {chunks}");
    }
}
