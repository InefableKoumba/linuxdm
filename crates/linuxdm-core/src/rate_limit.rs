use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// Smooth token-bucket bandwidth limiter (ENG-09).
/// Supports live limit updates (`set_limit`) without restarting active downloads.
/// A limit of `0` means unlimited.
pub struct RateLimiter {
    limit_bps: AtomicU64,
    state: Mutex<BucketState>,
}

impl RateLimiter {
    pub fn new(limit_bps: Option<u64>) -> Self {
        let bps = limit_bps.unwrap_or(0);
        Self {
            limit_bps: AtomicU64::new(bps),
            state: Mutex::new(BucketState {
                tokens: (bps as f64 * 0.25).max(16_384.0),
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_limit(&self, limit_bps: Option<u64>) {
        let bps = limit_bps.unwrap_or(0);
        self.limit_bps.store(bps, Ordering::Relaxed);
        if let Ok(mut st) = self.state.lock() {
            st.last_refill = Instant::now();
            if bps > 0 {
                let burst = burst_capacity(bps);
                if st.tokens > burst {
                    st.tokens = burst;
                }
            }
        }
    }

    pub fn limit(&self) -> Option<u64> {
        let v = self.limit_bps.load(Ordering::Relaxed);
        if v == 0 {
            None
        } else {
            Some(v)
        }
    }

    /// Consume `bytes` from the bucket, sleeping smoothly if the rate limit is exceeded.
    pub async fn acquire(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let mut remaining = bytes as f64;

        loop {
            let bps = self.limit_bps.load(Ordering::Relaxed);
            if bps == 0 {
                return;
            }

            let wait_dur = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                let elapsed = now.duration_since(st.last_refill).as_secs_f64();
                st.last_refill = now;

                let rate = bps as f64;
                let burst = burst_capacity(bps);
                st.tokens = (st.tokens + elapsed * rate).min(burst);

                if st.tokens >= remaining {
                    st.tokens -= remaining;
                    None
                } else {
                    // Consume whatever tokens are available and wait for the deficit
                    let deficit = remaining - st.tokens.max(0.0);
                    st.tokens = 0.0;
                    remaining = deficit;
                    // Sleep in small slices (<= 100 ms) so live limit changes take effect promptly
                    let needed_secs = deficit / rate;
                    let capped_secs = needed_secs.min(0.1).max(0.005);
                    Some(Duration::from_secs_f64(capped_secs))
                }
            };

            match wait_dur {
                None => return,
                Some(dur) => tokio::time::sleep(dur).await,
            }
        }
    }
}

fn burst_capacity(bps: u64) -> f64 {
    // Allow ~250ms burst (min 16 KiB) for smooth TCP reads without spiky bursts
    ((bps as f64) * 0.25).max(16_384.0)
}
