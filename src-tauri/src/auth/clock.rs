//! Deterministic clock abstraction enabling exact 30-minute inactivity-lock testing
//! without weakening production timeout defaults.

use std::sync::{Arc, RwLock};

use chrono::{DateTime, Duration, Utc};

use crate::audit::truncate_to_micros;

/// Time source abstraction used by `AuthService` for session expiration and inactivity checks.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

/// Production wall-clock implementation backed by `Utc::now()`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        truncate_to_micros(Utc::now())
    }
}

/// Thread-safe controllable clock for deterministic session and inactivity timeout tests.
#[derive(Debug, Clone)]
pub struct MockClock {
    current: Arc<RwLock<DateTime<Utc>>>,
}

impl MockClock {
    pub fn new(initial: DateTime<Utc>) -> Self {
        Self {
            current: Arc::new(RwLock::new(truncate_to_micros(initial))),
        }
    }

    pub fn now_utc() -> Self {
        Self::new(Utc::now())
    }

    pub fn set(&self, dt: DateTime<Utc>) {
        if let Ok(mut guard) = self.current.write() {
            *guard = truncate_to_micros(dt);
        }
    }

    pub fn advance(&self, delta: Duration) {
        if let Ok(mut guard) = self.current.write() {
            *guard = truncate_to_micros(*guard + delta);
        }
    }

    pub fn advance_mins(&self, mins: i64) {
        self.advance(Duration::minutes(mins));
    }

    pub fn advance_secs(&self, secs: i64) {
        self.advance(Duration::seconds(secs));
    }
}

impl Clock for MockClock {
    fn now(&self) -> DateTime<Utc> {
        self.current
            .read()
            .map(|guard| *guard)
            .unwrap_or_else(|_| truncate_to_micros(Utc::now()))
    }
}
