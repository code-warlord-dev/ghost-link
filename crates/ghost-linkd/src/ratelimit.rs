//! In-memory ingress rate limiting for admitted private chats (ADR-0007, I15).
//!
//! This module implements bounded token buckets per `(from_id, chat_id,
//! stream)` with continuous refill from per-minute rates, album media-group
//! reservations that consume one message token per `(chat_id, media_group_id)`,
//! and a throttled static-warning window (at most one warning per chat per 60
//! seconds). State is memory-only and resets on daemon restart. Nothing in
//! this module logs or stores message text, captions, command arguments, or
//! callback data.

use std::collections::BTreeMap;
use std::sync::Arc;

use ghost_link_core::AcceptedUpdate;

use crate::config::RateLimitsConfig;

/// Maximum number of tracked token buckets (bounded memory).
pub const MAX_TRACKED_BUCKETS: usize = 512;
/// Maximum number of tracked album media-group reservations.
pub const MAX_ALBUM_RESERVATIONS: usize = 512;
/// Maximum number of tracked per-chat warning windows.
pub const MAX_WARNING_CHATS: usize = 512;
/// Idle bucket age after which a bucket is eligible for garbage collection.
pub const IDLE_BUCKET_TTL_MS: u64 = 10 * 60 * 1000;
/// Album reservation TTL (15 seconds, longer than the 3-second album collection maximum).
pub const ALBUM_RESERVATION_TTL_MS: u64 = 15_000;
/// Minimum interval between static rate-limit warnings for one chat.
pub const WARNING_WINDOW_MS: u64 = 60_000;
/// Floating-point tolerance used when checking whether a token is available.
const TOKEN_EPSILON: f64 = 1e-9;

/// Injectable monotonic millisecond clock used by the rate limiter.
pub type RateClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Independent ingress buckets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RateLimitStream {
    /// Text, media, non-emergency commands, and album items.
    Message,
    /// Telegram callback queries and inline-button actions.
    Callback,
    /// `/cancel` and `/stop` (including optional valid `@bot` suffix).
    Emergency,
}

/// Outcome of one rate-limit admission check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateLimitDecision {
    /// The update may proceed (token consumed or covered by an album reservation).
    Allowed,
    /// The update must be dropped without inbox/parse/backend/actions.
    Dropped {
        /// Whether a static content-free warning is due for this chat.
        warning: bool,
    },
}

impl RateLimitDecision {
    /// Returns whether the update was allowed.
    #[cfg(test)]
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// One token bucket with a continuously refilled fractional token balance.
#[derive(Clone, Copy, Debug)]
struct TokenBucket {
    tokens: f64,
    last_refill_ms: u64,
    last_seen_ms: u64,
}

/// One album media-group reservation (allowed or denied) with fixed expiry.
#[derive(Clone, Copy, Debug)]
struct AlbumReservation {
    denied: bool,
    expires_at_ms: u64,
    last_seen_ms: u64,
}

/// Bounded in-memory ingress rate limiter.
pub struct RateLimiter {
    config: RateLimitsConfig,
    clock: RateClock,
    buckets: BTreeMap<(u64, i64, RateLimitStream), TokenBucket>,
    albums: BTreeMap<(i64, String), AlbumReservation>,
    warnings: BTreeMap<i64, u64>,
}

impl RateLimiter {
    /// Creates a limiter with an injected millisecond clock (deterministic tests).
    pub fn with_clock(config: RateLimitsConfig, clock: RateClock) -> Self {
        Self {
            config,
            clock,
            buckets: BTreeMap::new(),
            albums: BTreeMap::new(),
            warnings: BTreeMap::new(),
        }
    }

    /// Returns the immutable validated configuration used by this limiter.
    #[cfg(test)]
    pub const fn config(&self) -> RateLimitsConfig {
        self.config
    }

    /// Checks a normal message/media/non-emergency command update.
    ///
    /// When `media_group_id` is present, the album reservation rules apply:
    /// the first item of a group consumes one message token, covered members
    /// do not consume additional tokens even if the bucket is depleted, and a
    /// denied group is marked denied for the reservation TTL so all remaining
    /// items are dropped without partial inbox rows.
    pub fn check_message(
        &mut self,
        from_id: u64,
        chat_id: i64,
        media_group_id: Option<&str>,
    ) -> RateLimitDecision {
        if !self.config.enabled {
            return RateLimitDecision::Allowed;
        }
        let now = self.now_ms();
        if let Some(group_id) = media_group_id {
            return self.check_album_message(from_id, chat_id, group_id, now);
        }
        self.consume_or_drop(from_id, chat_id, RateLimitStream::Message, now, true)
    }

    /// Checks a callback query action. Over-limit callbacks are dropped
    /// silently (no callback answer or warning message is sent).
    pub fn check_callback(&mut self, from_id: u64, chat_id: i64) -> RateLimitDecision {
        if !self.config.enabled {
            return RateLimitDecision::Allowed;
        }
        let now = self.now_ms();
        self.consume_or_drop(from_id, chat_id, RateLimitStream::Callback, now, false)
    }

    /// Checks an emergency `/cancel` or `/stop` command.
    pub fn check_emergency(&mut self, from_id: u64, chat_id: i64) -> RateLimitDecision {
        if !self.config.enabled {
            return RateLimitDecision::Allowed;
        }
        let now = self.now_ms();
        self.consume_or_drop(from_id, chat_id, RateLimitStream::Emergency, now, true)
    }

    fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    fn bucket_params(&self, stream: RateLimitStream) -> (f64, f64) {
        let (capacity, refill_per_min) = match stream {
            RateLimitStream::Message => (
                self.config.message_capacity,
                self.config.message_refill_per_min,
            ),
            RateLimitStream::Callback => (
                self.config.callback_capacity,
                self.config.callback_refill_per_min,
            ),
            RateLimitStream::Emergency => (
                self.config.emergency_capacity,
                self.config.emergency_refill_per_min,
            ),
        };
        (f64::from(capacity), f64::from(refill_per_min) / 60.0)
    }

    fn consume_or_drop(
        &mut self,
        from_id: u64,
        chat_id: i64,
        stream: RateLimitStream,
        now: u64,
        allow_warning: bool,
    ) -> RateLimitDecision {
        if self.take_token(from_id, chat_id, stream, now) {
            RateLimitDecision::Allowed
        } else if allow_warning {
            self.drop_decision(chat_id, now)
        } else {
            RateLimitDecision::Dropped { warning: false }
        }
    }

    fn check_album_message(
        &mut self,
        from_id: u64,
        chat_id: i64,
        group_id: &str,
        now: u64,
    ) -> RateLimitDecision {
        self.gc_albums(now);
        let key = (chat_id, group_id.to_owned());
        if let Some(existing) = self.albums.get(&key).copied() {
            if existing.expires_at_ms > now {
                if let Some(stored) = self.albums.get_mut(&key) {
                    stored.last_seen_ms = stored.last_seen_ms.max(now);
                }
                return if existing.denied {
                    self.drop_decision(chat_id, now)
                } else {
                    RateLimitDecision::Allowed
                };
            }
            self.albums.remove(&key);
        }

        let allowed = self.take_token(from_id, chat_id, RateLimitStream::Message, now);
        let reservation = AlbumReservation {
            denied: !allowed,
            expires_at_ms: now.saturating_add(ALBUM_RESERVATION_TTL_MS),
            last_seen_ms: now,
        };
        self.insert_album_reservation(key, reservation);
        if allowed {
            RateLimitDecision::Allowed
        } else {
            self.drop_decision(chat_id, now)
        }
    }

    fn take_token(
        &mut self,
        from_id: u64,
        chat_id: i64,
        stream: RateLimitStream,
        now: u64,
    ) -> bool {
        let (capacity, refill_per_second) = self.bucket_params(stream);
        self.gc_buckets(now);
        let key = (from_id, chat_id, stream);
        if !self.buckets.contains_key(&key) {
            self.make_room_for_bucket();
            self.buckets.insert(
                key,
                TokenBucket {
                    tokens: capacity,
                    last_refill_ms: now,
                    last_seen_ms: now,
                },
            );
        }
        let Some(bucket) = self.buckets.get_mut(&key) else {
            return false;
        };
        if now > bucket.last_refill_ms {
            let elapsed_ms = now - bucket.last_refill_ms;
            let added = (elapsed_ms as f64 / 1000.0) * refill_per_second;
            bucket.tokens = (bucket.tokens + added).min(capacity);
            bucket.last_refill_ms = now;
        }
        bucket.last_seen_ms = bucket.last_seen_ms.max(now);
        if bucket.tokens + TOKEN_EPSILON >= 1.0 {
            bucket.tokens = (bucket.tokens - 1.0).max(0.0);
            true
        } else {
            false
        }
    }

    fn gc_buckets(&mut self, now: u64) {
        self.buckets
            .retain(|_, bucket| now.saturating_sub(bucket.last_seen_ms) < IDLE_BUCKET_TTL_MS);
    }

    fn make_room_for_bucket(&mut self) {
        if self.buckets.len() < MAX_TRACKED_BUCKETS {
            return;
        }
        let mut victim: Option<((u64, i64, RateLimitStream), u64)> = None;
        for (key, bucket) in &self.buckets {
            let should_replace = match &victim {
                None => true,
                Some((_, oldest_seen)) => bucket.last_seen_ms < *oldest_seen,
            };
            if should_replace {
                victim = Some((*key, bucket.last_seen_ms));
            }
        }
        if let Some((key, _)) = victim {
            self.buckets.remove(&key);
        }
    }

    fn gc_albums(&mut self, now: u64) {
        let expired: Vec<(i64, String)> = self
            .albums
            .iter()
            .filter(|(_, reservation)| now >= reservation.expires_at_ms)
            .map(|(key, _)| key.clone())
            .collect();
        for key in expired {
            self.albums.remove(&key);
        }
    }

    fn insert_album_reservation(&mut self, key: (i64, String), reservation: AlbumReservation) {
        if self.albums.len() >= MAX_ALBUM_RESERVATIONS && !self.albums.contains_key(&key) {
            let mut victim: Option<((i64, String), u64)> = None;
            for (existing_key, existing) in &self.albums {
                let should_replace = match &victim {
                    None => true,
                    Some((_, oldest_seen)) => existing.last_seen_ms < *oldest_seen,
                };
                if should_replace {
                    victim = Some((existing_key.clone(), existing.last_seen_ms));
                }
            }
            if let Some((victim_key, _)) = victim {
                self.albums.remove(&victim_key);
            }
        }
        self.albums.insert(key, reservation);
    }

    fn drop_decision(&mut self, chat_id: i64, now: u64) -> RateLimitDecision {
        RateLimitDecision::Dropped {
            warning: self.take_warning_slot(chat_id, now),
        }
    }

    fn take_warning_slot(&mut self, chat_id: i64, now: u64) -> bool {
        self.gc_warnings(now);
        if self.warnings.contains_key(&chat_id) {
            return false;
        }
        if self.warnings.len() >= MAX_WARNING_CHATS {
            return false;
        }
        self.warnings.insert(chat_id, now);
        true
    }

    fn gc_warnings(&mut self, now: u64) {
        self.warnings
            .retain(|_, last_warning_ms| now.saturating_sub(*last_warning_ms) < WARNING_WINDOW_MS);
    }
}

/// Returns whether an admitted update is a valid `/cancel` or `/stop` command.
///
/// Messages with any attachment (including captioned media) never execute
/// slash commands and therefore always use the Message stream.
pub fn is_emergency_update(accepted: &AcceptedUpdate) -> bool {
    accepted.attachment().is_none() && accepted.text().is_some_and(is_emergency_command_text)
}

/// Pure emergency-command classifier matching the strict command parser rules.
///
/// Accepts only a single-token `/cancel` or `/stop` with an optional valid
/// Telegram `@bot` suffix (`[A-Za-z0-9_]+`), leading/trailing whitespace, and
/// no extra arguments. This runs before general command parsing so emergency
/// interrupts use the independent Emergency bucket.
pub fn is_emergency_command_text(text: &str) -> bool {
    let mut tokens = text.split_whitespace();
    let Some(token) = tokens.next() else {
        return false;
    };
    if tokens.next().is_some() {
        return false;
    }
    let Some(command) = token.strip_prefix('/') else {
        return false;
    };
    let name = match command.split_once('@') {
        Some((name, bot_name)) => {
            let valid_bot_name = !bot_name.is_empty()
                && bot_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            if !valid_bot_name {
                return false;
            }
            name
        }
        None => command,
    };
    matches!(name, "cancel" | "stop")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use ghost_link_core::{
        Admission, ChatKind, Command, CommandParse, MessageAttachment, MessageUpdate, admit_update,
        parse_command_input,
    };

    use super::*;

    fn config_with(capacity: u32, refill_per_min: u32) -> RateLimitsConfig {
        RateLimitsConfig {
            enabled: true,
            message_capacity: capacity,
            message_refill_per_min: refill_per_min,
            callback_capacity: capacity,
            callback_refill_per_min: refill_per_min,
            emergency_capacity: capacity,
            emergency_refill_per_min: refill_per_min,
        }
    }

    fn limiter_with(config: RateLimitsConfig) -> (RateLimiter, Arc<AtomicU64>) {
        let now = Arc::new(AtomicU64::new(0));
        let clock_now = Arc::clone(&now);
        let limiter =
            RateLimiter::with_clock(config, Arc::new(move || clock_now.load(Ordering::SeqCst)));
        (limiter, now)
    }

    #[test]
    fn burst_then_continuous_refill_and_restart_reset() {
        let config = config_with(2, 60);
        let (mut limiter, now) = limiter_with(config);
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: true }
        );

        now.store(500, Ordering::SeqCst);
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: false }
        );

        now.store(1_000, Ordering::SeqCst);
        assert!(limiter.check_message(1, 10, None).is_allowed());

        now.store(3_000, Ordering::SeqCst);
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: false }
        );

        let mut restarted = RateLimiter::with_clock(config, {
            let value = Arc::new(AtomicU64::new(3_000));
            Arc::new(move || value.load(Ordering::SeqCst))
        });
        assert!(restarted.check_message(1, 10, None).is_allowed());
        assert!(restarted.check_message(1, 10, None).is_allowed());
        assert!(!restarted.check_message(1, 10, None).is_allowed());
    }

    #[test]
    fn streams_and_keys_are_isolated() {
        let (mut limiter, _) = limiter_with(config_with(1, 1));
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert!(!limiter.check_message(1, 10, None).is_allowed());
        assert!(limiter.check_callback(1, 10).is_allowed());
        assert!(!limiter.check_callback(1, 10).is_allowed());
        assert!(limiter.check_emergency(1, 10).is_allowed());
        assert!(!limiter.check_emergency(1, 10).is_allowed());

        assert!(limiter.check_message(1, 11, None).is_allowed());
        assert!(!limiter.check_message(1, 11, None).is_allowed());
        assert!(limiter.check_message(2, 10, None).is_allowed());
        assert!(!limiter.check_message(2, 10, None).is_allowed());
    }

    #[test]
    fn emergency_classifier_matches_command_parser() {
        let cases = [
            "/cancel",
            "/stop",
            "/cancel@ghost_link_bot",
            "/stop@A_B",
            "  /cancel  ",
            "\n/stop\t",
            "/CANCEL",
            "/stop@",
            "/cancel@bad-name",
            "/cancel extra",
            "/stop@bot extra",
            "/start",
            "/cancelled",
            "cancel",
            "plain /cancel",
            "/mode",
            "/mode pult",
            "/mode bridge",
            "/mode@ghost_link_bot bridge",
            "/alias",
            "/alias work",
            "/alias work ses_123",
            "/alias Work",
            "/alias work ../etc",
            "/aliases",
            "/aliases extra",
            "/unalias",
            "/unalias work",
            "/unalias Work",
            "",
        ];
        for text in cases {
            let parser_says_cancel = matches!(
                parse_command_input(text),
                CommandParse::Command(Command::Cancel)
            );
            assert_eq!(
                is_emergency_command_text(text),
                parser_says_cancel,
                "classifier diverged for {text:?}"
            );
        }
        for text in [
            "/mode",
            "/mode pult",
            "/mode bridge",
            "/mode@ghost_link_bot bridge",
        ] {
            assert!(matches!(
                parse_command_input(text),
                CommandParse::Command(Command::Mode(_))
            ));
            assert!(
                !is_emergency_command_text(text),
                "/mode must use the Message stream in both modes: {text:?}"
            );
        }
        for text in [
            "/alias work",
            "/alias work ses_123",
            "/aliases",
            "/unalias work",
        ] {
            assert!(
                matches!(parse_command_input(text), CommandParse::Command(_)),
                "{text:?} should parse as a command"
            );
            assert!(
                !is_emergency_command_text(text),
                "alias commands must use the Message stream: {text:?}"
            );
        }

        let update = MessageUpdate {
            update_id: 7,
            message_id: Some(1),
            media_group_id: None,
            from_id: Some(123),
            chat_id: 123,
            chat_kind: ChatKind::Private,
            text: Some("/cancel".to_owned()),
            message_date: 1_700_000_000,
            attachment: Some(MessageAttachment::Unsupported),
        };
        let Admission::Accepted(accepted) = admit_update(&update, &[123]) else {
            panic!("expected accepted update");
        };
        assert!(!is_emergency_update(&accepted));
    }

    #[test]
    fn album_reservation_consumes_one_token_and_covers_members() {
        let (mut limiter, _) = limiter_with(config_with(1, 1));
        assert!(limiter.check_message(1, 10, Some("group-a")).is_allowed());
        for _ in 0..9 {
            assert!(limiter.check_message(1, 10, Some("group-a")).is_allowed());
        }
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: true }
        );
        assert_eq!(
            limiter.check_message(1, 10, Some("group-b")),
            RateLimitDecision::Dropped { warning: false }
        );
    }

    #[test]
    fn denied_album_group_marks_members_without_consuming_tokens_and_expires() {
        let (mut limiter, now) = limiter_with(config_with(1, 60));
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 10, Some("denied-group")),
            RateLimitDecision::Dropped { warning: true }
        );

        now.store(1_000, Ordering::SeqCst);
        for _ in 0..9 {
            assert_eq!(
                limiter.check_message(1, 10, Some("denied-group")),
                RateLimitDecision::Dropped { warning: false }
            );
        }
        assert!(limiter.check_message(1, 10, None).is_allowed());

        now.store(15_000, Ordering::SeqCst);
        assert!(
            limiter
                .check_message(1, 10, Some("denied-group"))
                .is_allowed()
        );
    }

    #[test]
    fn album_reservation_expires_after_ttl() {
        let (mut limiter, now) = limiter_with(config_with(1, 1));
        assert!(limiter.check_message(1, 10, Some("expiring")).is_allowed());
        now.store(10_000, Ordering::SeqCst);
        assert!(limiter.check_message(1, 10, Some("expiring")).is_allowed());
        now.store(ALBUM_RESERVATION_TTL_MS, Ordering::SeqCst);
        assert_eq!(
            limiter.check_message(1, 10, Some("expiring")),
            RateLimitDecision::Dropped { warning: true }
        );
    }

    #[test]
    fn warning_window_is_one_per_chat_per_60s_and_callback_drops_are_silent() {
        let (mut limiter, now) = limiter_with(config_with(1, 1));
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: true }
        );
        now.store(59_999, Ordering::SeqCst);
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: false }
        );
        now.store(WARNING_WINDOW_MS, Ordering::SeqCst);
        assert!(limiter.check_message(1, 10, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 10, None),
            RateLimitDecision::Dropped { warning: true }
        );

        assert!(limiter.check_message(1, 11, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 11, None),
            RateLimitDecision::Dropped { warning: true }
        );

        assert!(limiter.check_callback(1, 12).is_allowed());
        assert_eq!(
            limiter.check_callback(1, 12),
            RateLimitDecision::Dropped { warning: false }
        );
        assert!(limiter.check_message(1, 12, None).is_allowed());
        assert_eq!(
            limiter.check_message(1, 12, None),
            RateLimitDecision::Dropped { warning: true }
        );
    }

    #[test]
    fn bucket_map_is_bounded_with_idle_gc_and_eviction() {
        let (mut limiter, now) = limiter_with(config_with(1, 1));
        for index in 0..MAX_TRACKED_BUCKETS {
            let chat_id = 1_000 + index as i64;
            assert!(
                limiter
                    .check_message(index as u64 + 1, chat_id, None)
                    .is_allowed()
            );
        }
        assert_eq!(limiter.buckets.len(), MAX_TRACKED_BUCKETS);
        assert!(limiter.check_message(999_999, 999_999, None).is_allowed());
        assert_eq!(limiter.buckets.len(), MAX_TRACKED_BUCKETS);

        assert!(
            limiter.check_message(1, 1_000, None).is_allowed(),
            "oldest bucket should have been evicted and start full"
        );

        now.store(IDLE_BUCKET_TTL_MS + 1, Ordering::SeqCst);
        assert!(limiter.check_message(5, 5_000, None).is_allowed());
        assert_eq!(limiter.buckets.len(), 1);
    }

    #[test]
    fn album_and_warning_maps_are_bounded() {
        let album_config = config_with(1_000, 10_000);
        let (mut limiter, _) = limiter_with(album_config);
        for index in 0..(MAX_ALBUM_RESERVATIONS + 50) {
            let group_id = format!("group-{index}");
            assert!(limiter.check_message(1, 10, Some(&group_id)).is_allowed());
        }
        assert_eq!(limiter.albums.len(), MAX_ALBUM_RESERVATIONS);

        let (mut warning_limiter, _) = limiter_with(config_with(1, 1));
        for index in 0..(MAX_WARNING_CHATS + 50) {
            let chat_id = 10_000 + index as i64;
            assert!(warning_limiter.check_message(1, chat_id, None).is_allowed());
            assert_eq!(
                warning_limiter.check_message(1, chat_id, None),
                RateLimitDecision::Dropped {
                    warning: index < MAX_WARNING_CHATS
                }
            );
        }
        assert_eq!(warning_limiter.warnings.len(), MAX_WARNING_CHATS);
    }

    #[test]
    fn disabled_bypasses_limits_without_tracking_state() {
        let mut config = config_with(1, 1);
        config.enabled = false;
        let (mut limiter, _) = limiter_with(config);
        for _ in 0..100 {
            assert!(limiter.check_message(1, 10, None).is_allowed());
            assert!(limiter.check_message(1, 10, Some("group")).is_allowed());
            assert!(limiter.check_callback(1, 10).is_allowed());
            assert!(limiter.check_emergency(1, 10).is_allowed());
        }
        assert!(limiter.buckets.is_empty());
        assert!(limiter.albums.is_empty());
        assert!(limiter.warnings.is_empty());
    }
}
