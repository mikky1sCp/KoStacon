//! Peer scoring, banning and per-connection token-bucket rate limiting
//! (v0.6.0).
//!
//! The table is intentionally simple and deterministic: each peer address has
//! an integer reputation score, an event counter, and an optional ban expiry.
//! Valid protocol messages earn a small reward up to [`MAX_SCORE`]; protocol
//! violations (malformed frames, handshake failures, rate-limit excess,
//! unsolicited invalid data) subtract [`VIOLATION_PENALTY`]. A peer whose score
//! falls to [`BAN_THRESHOLD`] or below is banned for [`BAN_SECS`] and all
//! further connections from that address are refused until the ban expires.
//!
//! All state is keyed by the peer's remote address string, so scores survive
//! individual connection churn and can be persisted by the node storage layer
//! (`PeerScoreRecord` in schema v4).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Starting reputation of a newly seen peer.
pub const INITIAL_SCORE: i64 = 100;
/// Maximum reputation a peer can accumulate.
pub const MAX_SCORE: i64 = 200;
/// Score at or below which a peer is banned.
pub const BAN_THRESHOLD: i64 = 0;
/// Default ban duration in seconds (1 hour).
pub const BAN_SECS: u64 = 3600;
/// Reward for a valid message (capped at `MAX_SCORE`).
pub const VALID_MESSAGE_REWARD: i64 = 1;
/// Penalty for a protocol violation / rate-limit excess.
pub const VIOLATION_PENALTY: i64 = 25;
/// Penalty for a handshake failure.
pub const HANDSHAKE_FAILURE_PENALTY: i64 = 10;

/// Kind of reputation event, used for metrics and deterministic penalties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerEvent {
    ValidMessage,
    InvalidMessage,
    HandshakeFailure,
    RateLimited,
    Banned,
}

/// Snapshot of one peer's reputation (serializable for RPC/diagnostics and
/// storage persistence).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerScore {
    pub addr: String,
    pub score: i64,
    pub events: u64,
    pub banned_until: u64,
    pub updated_at: u64,
}

impl PeerScore {
    pub fn is_banned(&self, now: u64) -> bool {
        self.banned_until > now
    }
}

/// Per-address reputation table.
#[derive(Clone, Debug)]
pub struct PeerScoring {
    peers: HashMap<String, PeerScore>,
    /// Number of ban decisions made (aggregate metric).
    bans_total: u64,
}

impl Default for PeerScoring {
    fn default() -> Self {
        Self::new()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl PeerScoring {
    pub fn new() -> Self {
        Self {
            peers: HashMap::new(),
            bans_total: 0,
        }
    }

    /// Record an event for `addr` at wall-clock time `now` (seconds). Returns
    /// the updated score snapshot.
    pub fn record_at(&mut self, addr: &str, event: PeerEvent, now: u64) -> PeerScore {
        let entry = self
            .peers
            .entry(addr.to_string())
            .or_insert_with(|| PeerScore {
                addr: addr.to_string(),
                score: INITIAL_SCORE,
                events: 0,
                banned_until: 0,
                updated_at: now,
            });
        entry.events = entry.events.saturating_add(1);
        entry.updated_at = now;
        match event {
            PeerEvent::ValidMessage => {
                if entry.score < BAN_THRESHOLD {
                    // Banned peers do not earn reputation while banned.
                } else {
                    entry.score = (entry.score + VALID_MESSAGE_REWARD).min(MAX_SCORE);
                }
            }
            PeerEvent::InvalidMessage => {
                entry.score = entry.score.saturating_sub(VIOLATION_PENALTY);
            }
            PeerEvent::HandshakeFailure => {
                entry.score = entry.score.saturating_sub(HANDSHAKE_FAILURE_PENALTY);
            }
            PeerEvent::RateLimited => {
                entry.score = entry.score.saturating_sub(VIOLATION_PENALTY);
            }
            PeerEvent::Banned => {
                entry.banned_until = now.saturating_add(BAN_SECS);
            }
        }
        if entry.score <= BAN_THRESHOLD && entry.banned_until <= now {
            entry.score = entry.score.max(BAN_THRESHOLD - VIOLATION_PENALTY);
            entry.banned_until = now.saturating_add(BAN_SECS);
            self.bans_total = self.bans_total.saturating_add(1);
        }
        entry.clone()
    }

    pub fn record(&mut self, addr: &str, event: PeerEvent) -> PeerScore {
        self.record_at(addr, event, now_secs())
    }

    pub fn is_banned_at(&self, addr: &str, now: u64) -> bool {
        self.peers.get(addr).is_some_and(|p| p.banned_until > now)
    }

    pub fn is_banned(&self, addr: &str) -> bool {
        self.is_banned_at(addr, now_secs())
    }

    pub fn score_of(&self, addr: &str) -> Option<&PeerScore> {
        self.peers.get(addr)
    }

    pub fn bans_total(&self) -> u64 {
        self.bans_total
    }

    /// Explicit ban (e.g. operator action or hard protocol violation).
    pub fn ban(&mut self, addr: &str, secs: u64) -> PeerScore {
        let now = now_secs();
        let entry = self
            .peers
            .entry(addr.to_string())
            .or_insert_with(|| PeerScore {
                addr: addr.to_string(),
                score: INITIAL_SCORE,
                events: 0,
                banned_until: 0,
                updated_at: now,
            });
        entry.events = entry.events.saturating_add(1);
        entry.score = entry.score.min(BAN_THRESHOLD - VIOLATION_PENALTY);
        entry.banned_until = now.saturating_add(secs.max(1));
        entry.updated_at = now;
        self.bans_total = self.bans_total.saturating_add(1);
        entry.clone()
    }

    pub fn snapshot(&self) -> Vec<PeerScore> {
        let mut v: Vec<PeerScore> = self.peers.values().cloned().collect();
        v.sort_by(|a, b| a.addr.cmp(&b.addr));
        v
    }

    /// Load persisted records (e.g. from storage schema v4 `peer_scores`).
    pub fn load_records(&mut self, records: &[PeerScore]) {
        for r in records {
            self.peers.insert(r.addr.clone(), r.clone());
        }
    }
}

/// Token-bucket rate limiter for one connection. `capacity` is the burst size
/// and `refill_per_sec` the sustained message rate.
#[derive(Clone, Debug)]
pub struct TokenBucket {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last: std::time::Instant,
}

impl TokenBucket {
    pub fn new(capacity: u32, refill_per_sec: f64) -> Self {
        let cap = capacity.max(1) as f64;
        Self {
            capacity: cap,
            tokens: cap,
            refill_per_sec: refill_per_sec.max(0.0),
            last: std::time::Instant::now(),
        }
    }

    /// Try to consume one token; returns `false` if the bucket is empty.
    pub fn try_acquire(&mut self) -> bool {
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Consume one token after a deterministic elapsed time (test helper).
    pub fn try_acquire_after(&mut self, elapsed_secs: f64) -> bool {
        self.tokens = (self.tokens + elapsed_secs * self.refill_per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoring_penalizes_and_bans_misbehaving_peers() {
        let mut s = PeerScoring::new();
        let addr = "10.0.0.1:18080";
        assert_eq!(s.record_at(addr, PeerEvent::ValidMessage, 100).score, 101);
        // Two violations: 101 -> 76 -> 51, still allowed.
        s.record_at(addr, PeerEvent::InvalidMessage, 100);
        let p = s.record_at(addr, PeerEvent::InvalidMessage, 100);
        assert_eq!(p.score, 51);
        assert!(!s.is_banned_at(addr, 100));
        // More violations cross the ban threshold.
        s.record_at(addr, PeerEvent::RateLimited, 100);
        s.record_at(addr, PeerEvent::InvalidMessage, 100);
        let p = s.record_at(addr, PeerEvent::InvalidMessage, 100);
        assert!(p.score <= BAN_THRESHOLD);
        assert!(s.is_banned_at(addr, 100));
        assert_eq!(s.bans_total(), 1);
        // Ban expires after BAN_SECS.
        assert!(!s.is_banned_at(addr, 100 + BAN_SECS + 1));
        // Explicit ban works immediately.
        let p = s.ban("10.0.0.2:1", 60);
        assert!(p.is_banned(now_secs()));
        assert!(s.is_banned("10.0.0.2:1"));
    }

    #[test]
    fn score_is_capped_and_valid_messages_earn_reputation() {
        let mut s = PeerScoring::new();
        let addr = "10.0.0.3:1";
        for _ in 0..500 {
            s.record_at(addr, PeerEvent::ValidMessage, 50);
        }
        assert_eq!(s.score_of(addr).unwrap().score, MAX_SCORE);
    }

    #[test]
    fn token_bucket_limits_burst_and_refills() {
        let mut b = TokenBucket::new(5, 2.0);
        for _ in 0..5 {
            assert!(b.try_acquire_after(0.0));
        }
        assert!(!b.try_acquire_after(0.0));
        // Half a second refills one token at 2/sec.
        assert!(b.try_acquire_after(0.5));
        assert!(!b.try_acquire_after(0.0));
        // Long idle refills to capacity, never beyond.
        assert!(b.try_acquire_after(100.0));
        for _ in 0..4 {
            assert!(b.try_acquire_after(0.0));
        }
        assert!(!b.try_acquire_after(0.0));
    }
}
