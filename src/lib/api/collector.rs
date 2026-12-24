//! `Collector` — the trait every API module implements.
//!
//! A collector knows how to talk to one external service (or two, behind a
//! provider enum). Pair it with a `Renderer` whose `Data` type matches
//! `Self::Output`, and the resulting `Module` is automatically driven by the
//! scheduler.

use crate::api::error::ApiError;
use async_trait::async_trait;
use chrono::{DateTime, Local};
use std::time::Duration;
use tokio::sync::Mutex;

#[async_trait]
pub trait Collector: Send + Sync {
    /// The normalized data this collector produces.
    type Output: Send + 'static;

    /// Stable identifier for logging and config lookup (e.g. `"weather"`).
    fn id(&self) -> &'static str;

    /// How often the collector should be re-polled. The scheduler uses this to
    /// avoid spamming APIs whose data changes slowly.
    fn refresh_interval(&self) -> Duration;

    /// Fetch one fresh value. Errors should be propagated; the scheduler logs
    /// and continues without tearing down the panel.
    async fn poll(&self) -> Result<Self::Output, ApiError>;
}

/// Tracks when a sport/golf/f1 collector first observed off-season, so the
/// renderer can show results/standings for a configured number of days before
/// going fully quiet. None of these providers (ESPN, jolpica) expose a real
/// "season/tournament/race ended on X" date once the off-season sets in — ESPN
/// keeps serving a stale `next_event` for team sports, golf's scoreboard just
/// goes empty, and jolpica's `/next` flips straight to next season's opener —
/// so this is tracked from the collector's own polling history instead.
///
/// Call once per `poll()`, after normalizing the response and determining
/// `is_offseason` for this snapshot. Returns the timestamp to stamp onto the
/// output (`None` while in-season; the moment off-season was first observed,
/// held steady across subsequent off-season polls, once it starts). Resets to
/// `None` the moment a new game/tournament/race is seen, so a next-day flicker
/// back to in-season doesn't leave a stale timestamp behind.
///
/// Caveat: this is in-memory, so a process restart during the off-season
/// resets the clock — results may reappear for up to the configured display
/// window after a restart.
pub async fn stamp_offseason_since(
    tracked: &Mutex<Option<DateTime<Local>>>,
    is_offseason: bool,
    now: DateTime<Local>,
) -> Option<DateTime<Local>> {
    let mut since = tracked.lock().await;
    if is_offseason {
        if since.is_none() {
            *since = Some(now);
        }
    } else {
        *since = None;
    }
    *since
}

/// `true` when `offseason_days` (from `{Sport,Golf,F1}Data::offseason_days_at`)
/// is still inside the configured `display_days` window — the renderer should
/// show results/standings/champion. `display_days == 0` always returns
/// `false` (today's "never show" behavior); `None` (in-season, or no
/// timestamp stamped yet) also returns `false`.
pub fn within_offseason_window(offseason_days: Option<i64>, display_days: u64) -> bool {
    offseason_days.is_some_and(|days| days < display_days as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn within_window_on_day_zero_through_display_days_minus_one() {
        assert!(within_offseason_window(Some(0), 7));
        assert!(within_offseason_window(Some(6), 7));
        assert!(!within_offseason_window(Some(7), 7));
        assert!(!within_offseason_window(Some(100), 7));
    }

    #[test]
    fn zero_display_days_never_shows() {
        assert!(!within_offseason_window(Some(0), 0));
    }

    #[test]
    fn none_never_shows() {
        assert!(!within_offseason_window(None, 7));
    }
}
