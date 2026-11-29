use std::{
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::Notify;

const MIN_BURST: u64 = 16 * 1024;

struct Bucket {
    rate: Option<u64>,
    balance: f64,
    at: Instant,
}

/// A process-wide token bucket limiting combined HTTP throughput. `None` means
/// unlimited. Waiters recompute their delay whenever the rate changes.
pub struct Throttle {
    bucket: Mutex<Bucket>,
    /// Lock-free fast path: every network chunk asks, and most of the time
    /// there is no limit at all.
    limited: AtomicBool,
    changed: Notify,
}

impl Throttle {
    pub fn new(rate: Option<u64>) -> Self {
        Self {
            bucket: Mutex::new(Bucket {
                rate,
                balance: 0.0,
                at: Instant::now(),
            }),
            limited: AtomicBool::new(rate.is_some()),
            changed: Notify::new(),
        }
    }

    pub fn set_rate(&self, rate: Option<u64>) {
        let mut bucket = self.lock();
        bucket.rate = rate;
        self.limited.store(rate.is_some(), Ordering::Release);
        drop(bucket);
        self.changed.notify_waiters();
    }

    pub async fn take(&self, bytes: usize) {
        if !self.limited.load(Ordering::Acquire) {
            return;
        }
        let mut charged = false;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let wait = {
                let mut bucket = self.lock();
                let Some(rate) = bucket.rate else { return };
                let now = Instant::now();
                let elapsed = now.duration_since(bucket.at).as_secs_f64();
                bucket.at = now;
                let burst = (rate / 4).max(MIN_BURST) as f64;
                bucket.balance = (bucket.balance + elapsed * rate as f64).min(burst);
                if !charged {
                    bucket.balance -= bytes as f64;
                    charged = true;
                }
                if bucket.balance >= 0.0 {
                    return;
                }
                Duration::from_secs_f64(-bucket.balance / rate as f64)
            };
            tokio::select! {
                biased;
                _ = notified => continue,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Bucket> {
        self.bucket
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[tokio::test]
    async fn takes_roughly_the_rate_time_after_the_initial_burst() {
        let throttle = Throttle::new(Some(100_000));
        let started = Instant::now();
        throttle.take(150_000).await;
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(1_100),
            "throttled too early: {elapsed:?}"
        );
        assert!(
            elapsed <= Duration::from_secs(5),
            "throttled too long: {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn releasing_the_limit_wakes_waiters_promptly() {
        let throttle = Arc::new(Throttle::new(Some(16 * 1024)));
        let waiting = {
            let throttle = Arc::clone(&throttle);
            tokio::spawn(async move {
                throttle.take(4 * 1024 * 1024).await;
            })
        };
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        throttle.set_rate(None);
        let result = tokio::time::timeout(Duration::from_millis(300), waiting).await;
        assert!(result.is_ok(), "waiter stayed blocked after unlimited");
    }

    #[tokio::test]
    async fn is_immediate_without_a_limit() {
        let throttle = Throttle::new(None);
        let started = Instant::now();
        throttle.take(1024 * 1024).await;
        assert!(started.elapsed() < Duration::from_millis(100));
    }
}
