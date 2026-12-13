//! Opt-in latency trace (`HYPRMCSR_VIEWER_TRACE=1`). Callers guard with
//! [`enabled`], so nothing is formatted or printed while it is off.

use std::time::Instant;

/// Whether the operator asked for the capture/first-frame trace.
pub fn enabled() -> bool {
    matches!(
        std::env::var("HYPRMCSR_VIEWER_TRACE").as_deref(),
        Ok("1") | Ok("true")
    )
}

/// Prints one stage relative to the monotonic process start `t0`.
pub fn log(t0: Instant, stage: &str, detail: std::fmt::Arguments<'_>) {
    eprintln!(
        "[viewer {:>9.3}ms] {stage}: {detail}",
        t0.elapsed().as_secs_f64() * 1e3
    );
}
