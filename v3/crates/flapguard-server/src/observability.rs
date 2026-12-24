use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_TRACKED_CLIENTS: usize = 10_000;

/// Lock-free Prometheus-compatible clinical server telemetry counters.
#[derive(Debug, Default)]
pub struct ServerMetrics {
    pub requests_total: AtomicU64,
    pub assessments_total: AtomicU64,
    pub artifacts_suppressed_total: AtomicU64,
    pub discharge_blocked_total: AtomicU64,
    pub idempotent_replays_total: AtomicU64,
    pub auth_rejected_total: AtomicU64,
    pub rate_limited_total: AtomicU64,
}

impl ServerMetrics {
    pub fn inc_requests(&self) {
        self.requests_total.fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_assessments(&self) {
        self.assessments_total.fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_artifacts_suppressed(&self) {
        self.artifacts_suppressed_total
            .fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_discharge_blocked(&self) {
        self.discharge_blocked_total.fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_idempotent_replays(&self) {
        self.idempotent_replays_total
            .fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_auth_rejected(&self) {
        self.auth_rejected_total.fetch_add(1, Ordering::Relaxed);
    }
    pub fn inc_rate_limited(&self) {
        self.rate_limited_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn render_prometheus(&self, audit_entries: usize, open_alert_patients: usize) -> String {
        format!(
            "# HELP flapguard_requests_total Total HTTP requests handled\n\
             # TYPE flapguard_requests_total counter\n\
             flapguard_requests_total {}\n\
             # HELP flapguard_assessments_total Total clinical perfusion assessments evaluated\n\
             # TYPE flapguard_assessments_total counter\n\
             flapguard_assessments_total {}\n\
             # HELP flapguard_artifacts_suppressed_total Total sensor detachment/artifact alarms suppressed\n\
             # TYPE flapguard_artifacts_suppressed_total counter\n\
             flapguard_artifacts_suppressed_total {}\n\
             # HELP flapguard_discharge_blocked_total Total unsafe discharges blocked with HTTP 409\n\
             # TYPE flapguard_discharge_blocked_total counter\n\
             flapguard_discharge_blocked_total {}\n\
             # HELP flapguard_idempotent_replays_total Total deduplicated Idempotency-Key replays\n\
             # TYPE flapguard_idempotent_replays_total counter\n\
             flapguard_idempotent_replays_total {}\n\
             # HELP flapguard_auth_rejected_total Total rejected SMART OAuth2 JWT requests (401/403)\n\
             # TYPE flapguard_auth_rejected_total counter\n\
             flapguard_auth_rejected_total {}\n\
             # HELP flapguard_rate_limited_total Total requests rejected with HTTP 429\n\
             # TYPE flapguard_rate_limited_total counter\n\
             flapguard_rate_limited_total {}\n\
             # HELP flapguard_audit_entries_total Current length of dual-signed PQC audit chain\n\
             # TYPE flapguard_audit_entries_total gauge\n\
             flapguard_audit_entries_total {}\n\
             # HELP flapguard_patients_with_open_alerts Current patients with unresolved clinical alerts\n\
             # TYPE flapguard_patients_with_open_alerts gauge\n\
             flapguard_patients_with_open_alerts {}\n",
            self.requests_total.load(Ordering::Relaxed),
            self.assessments_total.load(Ordering::Relaxed),
            self.artifacts_suppressed_total.load(Ordering::Relaxed),
            self.discharge_blocked_total.load(Ordering::Relaxed),
            self.idempotent_replays_total.load(Ordering::Relaxed),
            self.auth_rejected_total.load(Ordering::Relaxed),
            self.rate_limited_total.load(Ordering::Relaxed),
            audit_entries,
            open_alert_patients,
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct WindowCounter {
    window_start: Instant,
    count: u32,
}

/// Bounded pure-Rust per-client fixed-window rate limiter (OOM-safe under key flooding).
pub struct RateLimiter {
    limit_per_window: u32,
    window: Duration,
    buckets: Mutex<HashMap<String, WindowCounter>>,
}

impl RateLimiter {
    pub fn new(limit_per_window: u32, window: Duration) -> Self {
        Self {
            limit_per_window: limit_per_window.max(1),
            window: if window.is_zero() {
                Duration::from_secs(60)
            } else {
                window
            },
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn from_env() -> Self {
        let per_min = std::env::var("FLAPGUARD_RATE_LIMIT_PER_MIN")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(600);
        Self::new(per_min, Duration::from_secs(60))
    }

    /// Returns `Ok(())` if allowed, or `Err(retry_after_secs)` if rate-limited.
    pub fn check(&self, client_key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return Ok(());
        };
        if map.len() >= MAX_TRACKED_CLIENTS && !map.contains_key(client_key) {
            map.retain(|_, v| now.duration_since(v.window_start) < self.window);
            if map.len() >= MAX_TRACKED_CLIENTS {
                return Err(self.window.as_secs().max(1));
            }
        }
        let entry = map.entry(client_key.to_owned()).or_insert(WindowCounter {
            window_start: now,
            count: 0,
        });
        let elapsed = now.duration_since(entry.window_start);
        if elapsed >= self.window {
            entry.window_start = now;
            entry.count = 1;
            return Ok(());
        }
        if entry.count >= self.limit_per_window {
            let rem = self.window.saturating_sub(elapsed).as_secs().max(1);
            return Err(rem);
        }
        entry.count = entry.count.saturating_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_blocks_after_limit_with_retry_after() {
        let rl = RateLimiter::new(3, Duration::from_secs(60));
        assert!(rl.check("client-a").is_ok());
        assert!(rl.check("client-a").is_ok());
        assert!(rl.check("client-a").is_ok());
        let retry = rl.check("client-a").expect_err("4th must be limited");
        assert!(retry >= 1);
        assert!(rl.check("client-b").is_ok());
    }
}
