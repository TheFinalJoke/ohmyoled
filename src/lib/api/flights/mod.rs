//! Flights module — aircraft within a user-defined radius, from OpenSky
//! (anonymous or OAuth2-registered) or adsb.lol.
//!
//! Each provider's free tier has a hard daily rate limit, so the collector
//! picks a default poll interval that keeps the *whole day's* worth of
//! polling under budget (with a safety margin), rather than a single
//! hardcoded cadence:
//!
//! | Provider          | Daily budget      | Cost model                     |
//! |--------------------|-------------------|---------------------------------|
//! | OpenSky, anonymous | 400 credits       | 1-4 credits/req, scales w/ bbox |
//! | OpenSky, OAuth2     | 4,000 credits     | same cost model                 |
//! | adsb.lol, keyless  | 500 requests      | flat 1 request/req              |
//! | adsb.lol, keyed    | 1,000 requests    | flat 1 request/req              |
//!
//! A config's explicit `cache_ttl_secs` always overrides this default (see
//! `module_with_ttl` in `modules::registry`).

use crate::api::collector::Collector;
use crate::api::error::ApiError;
use async_trait::async_trait;
use std::time::Duration;

pub mod adsblol;
pub mod model;
pub mod opensky;

pub use model::{bearing_octant, FlightInfo, FlightSnapshot};

use adsblol::{AdsbLolConfig, AdsbLolProvider};
use opensky::{OpenSkyConfig, OpenSkyProvider};

/// Never poll faster than this regardless of how generous the computed
/// budget is — matches the collector's own reasoning about aircraft
/// movement per tick (~12 km at typical cruise for a 30s sample).
const MIN_POLL_SECS: u64 = 30;
/// Spend at most this fraction of the documented daily budget, so normal
/// jitter (retries, a slightly-too-early restart) doesn't tip into a 429.
const BUDGET_SAFETY_MARGIN: f64 = 0.9;

const OPENSKY_ANONYMOUS_DAILY_CREDITS: u32 = 400;
const OPENSKY_AUTHENTICATED_DAILY_CREDITS: u32 = 4_000;
const ADSBLOL_KEYLESS_DAILY_REQUESTS: u32 = 500;
const ADSBLOL_KEYED_DAILY_REQUESTS: u32 = 1_000;

pub enum FlightsSource {
    OpenSky(OpenSkyProvider),
    AdsbLol(AdsbLolProvider),
}

impl FlightsSource {
    pub async fn poll(&self) -> Result<FlightSnapshot, ApiError> {
        match self {
            Self::OpenSky(c) => c.poll().await,
            Self::AdsbLol(c) => c.poll().await,
        }
    }
}

pub struct FlightsCollector {
    source: FlightsSource,
    refresh: Duration,
}

impl FlightsCollector {
    pub fn from_opensky(cfg: OpenSkyConfig) -> Result<Self, ApiError> {
        let provider = OpenSkyProvider::new(cfg)?;
        let refresh = opensky_refresh_interval(&provider);
        Ok(Self { source: FlightsSource::OpenSky(provider), refresh })
    }

    pub fn from_adsblol(cfg: AdsbLolConfig) -> Result<Self, ApiError> {
        let provider = AdsbLolProvider::new(cfg)?;
        let refresh = adsblol_refresh_interval(&provider);
        Ok(Self { source: FlightsSource::AdsbLol(provider), refresh })
    }
}

#[async_trait]
impl Collector for FlightsCollector {
    type Output = FlightSnapshot;

    fn id(&self) -> &'static str {
        "flights"
    }

    fn refresh_interval(&self) -> Duration {
        self.refresh
    }

    async fn poll(&self) -> Result<FlightSnapshot, ApiError> {
        self.source.poll().await
    }
}

/// Default poll interval that spends at most `BUDGET_SAFETY_MARGIN` of
/// OpenSky's daily credit budget (400 anonymous / 4,000 authenticated),
/// accounting for this provider's per-request credit cost (which scales
/// with its configured bbox area).
fn opensky_refresh_interval(p: &OpenSkyProvider) -> Duration {
    let daily_budget = if p.is_authenticated() {
        OPENSKY_AUTHENTICATED_DAILY_CREDITS
    } else {
        OPENSKY_ANONYMOUS_DAILY_CREDITS
    };
    budgeted_interval(daily_budget, p.credits_per_request())
}

/// Default poll interval that spends at most `BUDGET_SAFETY_MARGIN` of
/// adsb.lol's daily request budget (500 keyless / 1,000 with a free key).
/// adsb.lol's cost model is flat — 1 request per poll, regardless of
/// radius — unlike OpenSky's bbox-area-scaled credits.
fn adsblol_refresh_interval(p: &AdsbLolProvider) -> Duration {
    let daily_budget = if p.has_api_key() {
        ADSBLOL_KEYED_DAILY_REQUESTS
    } else {
        ADSBLOL_KEYLESS_DAILY_REQUESTS
    };
    budgeted_interval(daily_budget, 1)
}

/// Shared math: given a daily budget (credits or requests) and the cost of
/// one poll, compute the interval that spends at most `BUDGET_SAFETY_MARGIN`
/// of that budget per day, floored at `MIN_POLL_SECS`.
fn budgeted_interval(daily_budget: u32, cost_per_request: u32) -> Duration {
    const SECS_PER_DAY: f64 = 86_400.0;
    let safe_budget = (daily_budget as f64 * BUDGET_SAFETY_MARGIN).max(1.0);
    let max_requests_per_day = safe_budget / cost_per_request.max(1) as f64;
    let secs = (SECS_PER_DAY / max_requests_per_day).ceil() as u64;
    Duration::from_secs(secs.max(MIN_POLL_SECS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgeted_interval_respects_floor() {
        // A huge budget (e.g. a feeder-tier adsb.lol key) would compute a
        // sub-30s interval on the raw math; the floor must still apply.
        let d = budgeted_interval(100_000, 1);
        assert_eq!(d, Duration::from_secs(MIN_POLL_SECS));
    }

    #[test]
    fn budgeted_interval_scales_with_cost() {
        let cheap = budgeted_interval(400, 1);
        let expensive = budgeted_interval(400, 4);
        assert!(expensive > cheap, "higher per-request cost should need a slower poll");
    }

    #[test]
    fn opensky_anonymous_default_stays_under_daily_budget() {
        let p = OpenSkyProvider::new(OpenSkyConfig {
            user_lat: 47.5116,
            user_lon: -122.15,
            radius_km: 100.0,
            airborne_only: true,
            client_id: None,
            client_secret: None,
        })
        .unwrap();
        let interval = opensky_refresh_interval(&p);
        let polls_per_day = 86_400.0 / interval.as_secs() as f64;
        let credits_per_day = polls_per_day * p.credits_per_request() as f64;
        assert!(
            credits_per_day <= OPENSKY_ANONYMOUS_DAILY_CREDITS as f64,
            "computed {credits_per_day} credits/day against a 400/day anonymous budget"
        );
    }

    #[test]
    fn opensky_authenticated_allows_faster_polling_than_anonymous() {
        let cfg = |client_id, client_secret| OpenSkyConfig {
            user_lat: 47.5116,
            user_lon: -122.15,
            radius_km: 100.0,
            airborne_only: true,
            client_id,
            client_secret,
        };
        let anon = OpenSkyProvider::new(cfg(None, None)).unwrap();
        let auth = OpenSkyProvider::new(cfg(Some("id".into()), Some("secret".into()))).unwrap();
        assert!(opensky_refresh_interval(&auth) < opensky_refresh_interval(&anon));
    }

    #[test]
    fn adsblol_keyed_allows_faster_polling_than_keyless() {
        let cfg = |api_key| AdsbLolConfig {
            user_lat: 47.5116,
            user_lon: -122.15,
            radius_km: 100.0,
            airborne_only: true,
            api_key,
        };
        let keyless = AdsbLolProvider::new(cfg(None)).unwrap();
        let keyed = AdsbLolProvider::new(cfg(Some("key".into()))).unwrap();
        assert!(adsblol_refresh_interval(&keyed) < adsblol_refresh_interval(&keyless));
    }

    #[test]
    fn adsblol_keyless_default_stays_under_daily_budget() {
        let p = AdsbLolProvider::new(AdsbLolConfig {
            user_lat: 47.5116,
            user_lon: -122.15,
            radius_km: 100.0,
            airborne_only: true,
            api_key: None,
        })
        .unwrap();
        let interval = adsblol_refresh_interval(&p);
        let requests_per_day = 86_400.0 / interval.as_secs() as f64;
        assert!(
            requests_per_day <= ADSBLOL_KEYLESS_DAILY_REQUESTS as f64,
            "computed {requests_per_day} requests/day against a 500/day keyless budget"
        );
    }
}
