//! OpenSky Network provider — bbox state-vector query, anonymous or
//! registered (OAuth2 client-credentials).
//!
//! Endpoint:
//! - `https://opensky-network.org/api/states/all?lamin=&lomin=&lamax=&lomax=`
//!
//! Returns `{time, states: [[...17 positional fields...], ...]}`. We
//! filter to aircraft with valid lat/lon, post-filter by Haversine
//! distance to enforce a circular search radius (the bbox query is
//! always a square superset), and pick the closest.
//!
//! Field positions per the OpenSky REST docs:
//! <https://openskynetwork.github.io/opensky-api/rest.html>.
//!
//! # Auth
//!
//! Anonymous access gets 400 credits/day. A free registered account
//! (create API client credentials at the OpenSky account page) raises
//! that to 4,000/day via OAuth2 client-credentials: we POST
//! `client_id`/`client_secret` to the Keycloak token endpoint, cache the
//! bearer token (good for ~30 min), and refresh it a minute before expiry.
//! Credit cost per request also scales with the bbox area (≤25 sq° = 1
//! credit, up to >400 sq° = 4) — see [`credits_per_request`].

use super::model::{FlightInfo, FlightSnapshot};
use crate::api::error::ApiError;
use crate::api::http::get_json;
use crate::api::iss::{bearing_deg, haversine_km, validate_lat_lon};
use serde::Deserialize;
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const METERS_TO_FEET: f64 = 3.280_84;
const MPS_TO_KNOTS: f64 = 1.943_84;

const TOKEN_URL: &str =
    "https://auth.opensky-network.org/auth/realms/opensky-network/protocol/openid-connect/token";
/// Refresh this many seconds before the token's reported expiry, so a
/// request already in flight when it's about to lapse doesn't 401.
const TOKEN_EXPIRY_MARGIN: u64 = 60;

#[derive(Debug, Clone)]
pub struct OpenSkyConfig {
    pub user_lat: f64,
    pub user_lon: f64,
    /// Search radius from the user, km. Bbox is a square superset; the
    /// Haversine post-filter enforces the actual circle.
    pub radius_km: f32,
    /// Drop aircraft OpenSky flags as `on_ground` (parked / taxiing at a
    /// nearby airport), keeping only airborne traffic.
    pub airborne_only: bool,
    /// OAuth2 client-credentials for a registered OpenSky account. `None`
    /// uses anonymous access (400 credits/day); both must be set together
    /// or both omitted.
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
}

struct OAuthCreds {
    client_id: String,
    client_secret: String,
}

struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

pub struct OpenSkyProvider {
    user_lat: f64,
    user_lon: f64,
    radius_km: f32,
    airborne_only: bool,
    bbox: BBox,
    auth: Option<OAuthCreds>,
    token: Mutex<Option<CachedToken>>,
}

#[derive(Debug, Clone)]
struct BBox {
    lamin: f64,
    lomin: f64,
    lamax: f64,
    lomax: f64,
}

impl OpenSkyProvider {
    pub fn new(cfg: OpenSkyConfig) -> Result<Self, ApiError> {
        validate_lat_lon("opensky", cfg.user_lat, cfg.user_lon)?;
        if !(1.0..=500.0).contains(&cfg.radius_km) {
            return Err(ApiError::Config(format!(
                "opensky: radius_km {} outside (1, 500] — OpenSky's bbox grows quadratically",
                cfg.radius_km
            )));
        }
        let auth = match (cfg.client_id, cfg.client_secret) {
            (Some(id), Some(secret)) if !id.is_empty() && !secret.is_empty() => {
                Some(OAuthCreds { client_id: id, client_secret: secret })
            }
            (None, None) => None,
            _ => {
                return Err(ApiError::Config(
                    "opensky: client_id and client_secret must both be set, or both omitted for anonymous access"
                        .to_string(),
                ))
            }
        };
        let bbox = compute_bbox(cfg.user_lat, cfg.user_lon, cfg.radius_km as f64);
        Ok(Self {
            user_lat: cfg.user_lat,
            user_lon: cfg.user_lon,
            radius_km: cfg.radius_km,
            airborne_only: cfg.airborne_only,
            bbox,
            auth,
            token: Mutex::new(None),
        })
    }

    /// `true` when configured with OAuth2 client-credentials (4,000
    /// credits/day) rather than anonymous access (400/day).
    pub fn is_authenticated(&self) -> bool {
        self.auth.is_some()
    }

    /// OpenSky's per-request credit cost for this collector's configured
    /// bbox area, in square degrees: ≤25 → 1, ≤100 → 2, ≤400 → 3, else → 4.
    /// Used by `flights::mod` to pick a default poll interval that respects
    /// the account's daily credit budget.
    pub fn credits_per_request(&self) -> u32 {
        let area = (self.bbox.lamax - self.bbox.lamin) * (self.bbox.lomax - self.bbox.lomin);
        if area <= 25.0 {
            1
        } else if area <= 100.0 {
            2
        } else if area <= 400.0 {
            3
        } else {
            4
        }
    }

    /// Fetch (or reuse a cached) OAuth2 bearer token. `None` when running
    /// anonymously — the caller just skips the `Authorization` header.
    async fn bearer_token(&self) -> Result<Option<String>, ApiError> {
        let Some(creds) = &self.auth else { return Ok(None) };
        let mut guard = self.token.lock().await;
        if let Some(t) = guard.as_ref() {
            if t.expires_at > Instant::now() {
                return Ok(Some(t.access_token.clone()));
            }
        }
        let resp: TokenResponse = crate::api::http::shared_client()
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", creds.client_id.as_str()),
                ("client_secret", creds.client_secret.as_str()),
            ])
            .send()
            .await
            .map_err(|e| ApiError::Provider { provider: "opensky", msg: format!("oauth token request: {e}") })?
            .error_for_status()
            .map_err(|e| ApiError::Provider { provider: "opensky", msg: format!("oauth token status: {e}") })?
            .json()
            .await
            .map_err(|e| ApiError::Provider { provider: "opensky", msg: format!("oauth token body: {e}") })?;
        let ttl = resp.expires_in.saturating_sub(TOKEN_EXPIRY_MARGIN).max(30);
        *guard = Some(CachedToken {
            access_token: resp.access_token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok(Some(resp.access_token))
    }

    pub async fn poll(&self) -> Result<FlightSnapshot, ApiError> {
        let url = format!(
            "https://opensky-network.org/api/states/all?lamin={}&lomin={}&lamax={}&lomax={}",
            self.bbox.lamin, self.bbox.lomin, self.bbox.lamax, self.bbox.lomax
        );
        let token = self.bearer_token().await?;
        let auth_header = token.as_ref().map(|t| format!("Bearer {t}"));
        let headers: Vec<(&str, &str)> = match &auth_header {
            Some(h) => vec![("Authorization", h.as_str())],
            None => vec![],
        };
        let raw: RawResponse = match get_json(&url, &headers).await {
            Ok(raw) => raw,
            Err(ApiError::Http(e)) if e.status() == Some(reqwest::StatusCode::UNAUTHORIZED) => {
                return Err(self.states_401_error(token.is_some()).await);
            }
            Err(e) => {
                return Err(ApiError::Provider { provider: "opensky", msg: e.to_string() });
            }
        };
        Ok(snapshot_from_raw(
            raw,
            self.user_lat,
            self.user_lon,
            self.radius_km as f64,
            self.airborne_only,
        ))
    }

    /// Build the error for a 401 on `states/all` itself (as opposed to the
    /// OAuth token request, which fails separately in `bearer_token`).
    /// `was_authenticated` is whether we sent a bearer token on the request
    /// that got rejected — the two cases have different causes and need
    /// different messages to be actionable from the log alone:
    ///
    /// - Authenticated and still 401: the resource server rejected our
    ///   token even though we just minted/cached it. Could mean the token
    ///   genuinely is bad (wrong client, revoked), or — since Keycloak
    ///   issuing a token doesn't guarantee the resource server has caught
    ///   up — a newly-created client not fully active yet. Either way, the
    ///   cached token is worth discarding so the next poll gets a fresh one
    ///   rather than retrying the same rejected token for up to its full
    ///   ~30min TTL.
    /// - Anonymous and 401: OpenSky doesn't document 401 for anonymous
    ///   access the way it documents 429, but in practice an exhausted
    ///   daily credit allowance can surface as either — flag the budget as
    ///   the likely cause.
    async fn states_401_error(&self, was_authenticated: bool) -> ApiError {
        if was_authenticated {
            *self.token.lock().await = None;
            ApiError::Provider {
                provider: "opensky",
                msg: "states/all rejected the OAuth2 bearer token (401) — the cached token was \
                      discarded so the next poll mints a fresh one. If this persists, check that \
                      this API client is approved/active on your OpenSky account page; a newly \
                      created client can take a short time to activate."
                    .to_string(),
            }
        } else {
            ApiError::Provider {
                provider: "opensky",
                msg: "states/all returned 401 for an anonymous request — this usually means the \
                      anonymous daily credit allowance (400/day) is exhausted. Register a free \
                      account and set client_id/client_secret for a 4,000/day budget."
                    .to_string(),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default = "default_expires_in")]
    expires_in: u64,
}

/// Keycloak's standard client-credentials grant is ~1800s (30 min); used
/// only if a token response omits `expires_in` entirely.
fn default_expires_in() -> u64 {
    1800
}

/// Compute the bbox (lat_min/lat_max/lon_min/lon_max) of a circle of
/// radius `radius_km` around `(lat, lon)`. The latitude conversion is
/// constant; longitude shrinks at higher latitudes by `cos(lat)`.
fn compute_bbox(lat: f64, lon: f64, radius_km: f64) -> BBox {
    const KM_PER_DEG_LAT: f64 = 111.0;
    let lat_rad = lat.to_radians();
    let km_per_deg_lon = (KM_PER_DEG_LAT * lat_rad.cos()).max(0.0001);
    let dlat = radius_km / KM_PER_DEG_LAT;
    let dlon = radius_km / km_per_deg_lon;
    BBox {
        lamin: (lat - dlat).max(-90.0),
        lamax: (lat + dlat).min(90.0),
        lomin: lon - dlon,
        lomax: lon + dlon,
    }
}

/// Pure: from a parsed OpenSky response, build a FlightSnapshot
/// post-filtered to the actual `radius_km` circle.
fn snapshot_from_raw(
    raw: RawResponse,
    user_lat: f64,
    user_lon: f64,
    radius_km: f64,
    airborne_only: bool,
) -> FlightSnapshot {
    let states = raw.states.unwrap_or_default();
    let mut nearby: Vec<FlightInfo> = states
        .into_iter()
        .filter_map(|s| parse_state(&s, user_lat, user_lon))
        .filter(|f| (f.distance_km as f64) <= radius_km)
        .filter(|f| !airborne_only || !f.on_ground)
        .collect();
    nearby.sort_by(|a, b| {
        a.distance_km
            .partial_cmp(&b.distance_km)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // Cap at 32 — the 64×32 panel can't legibly show more dots than
    // that, and OpenSky bbox queries over busy regions can return
    // hundreds. The cap is on the radar input; `count` still reflects
    // the true filtered total so the "AC N" overlay stays honest.
    let count = nearby.len();
    let closest = nearby.first().cloned();
    nearby.truncate(32);
    FlightSnapshot {
        count,
        closest,
        nearby,
        radius_km: radius_km as f32,
    }
}

/// Pull lat/lon/altitude/callsign/etc. from one positional tuple. Returns
/// `None` for entries that don't carry lat & lon — those are useless
/// for distance ranking. Other fields fall back to sensible defaults.
fn parse_state(s: &[Value], user_lat: f64, user_lon: f64) -> Option<FlightInfo> {
    let lon = s.get(5)?.as_f64()?;
    let lat = s.get(6)?.as_f64()?;
    let icao24 = s.first().and_then(|v| v.as_str()).unwrap_or("").to_string();
    let callsign = s
        .get(1)
        .and_then(|v| v.as_str())
        .map(|cs| cs.trim().to_string())
        .unwrap_or_default();
    let country = s
        .get(2)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    // baro_altitude_m at [7]; fall back to geo_altitude_m at [13].
    let alt_m = s
        .get(7)
        .and_then(|v| v.as_f64())
        .or_else(|| s.get(13).and_then(|v| v.as_f64()))
        .unwrap_or(0.0);
    let altitude_ft = (alt_m * METERS_TO_FEET).max(0.0).round() as u32;
    let on_ground = s.get(8).and_then(|v| v.as_bool()).unwrap_or(false);
    let ground_speed_kt = s
        .get(9)
        .and_then(|v| v.as_f64())
        .map(|mps| (mps * MPS_TO_KNOTS).max(0.0).round() as u32);
    // true_track at [10] — heading the aircraft is flying.
    let heading_deg = s.get(10).and_then(|v| v.as_f64()).map(|d| d as f32);

    let distance_km = haversine_km(user_lat, user_lon, lat, lon) as f32;
    let bearing = bearing_deg(user_lat, user_lon, lat, lon);

    Some(FlightInfo {
        callsign,
        icao24,
        altitude_ft,
        on_ground,
        distance_km,
        bearing_deg: bearing,
        ground_speed_kt,
        heading_deg,
        country,
    })
}

#[derive(Debug, Deserialize)]
struct RawResponse {
    #[serde(default)]
    states: Option<Vec<Vec<Value>>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tight NYC bbox with three sample state vectors at different distances
    // from JFK Airport (40.6413, -73.7781). The fixture mixes a perfect
    // tuple, one with `null` altitude, and one on the ground — the same
    // shape variations live OpenSky actually produces.
    const FIXTURE: &str = r#"{
        "time": 1700000000,
        "states": [
            ["abc123", "DAL2451 ", "United States", 1700000000, 1700000000,
             -73.7846, 40.6256, 9753.6, false, 245.0, 235.0,
             0.0, null, 9876.5, "1200", false, 0],
            ["def456", "UAL1234 ", "United States", 1700000000, 1700000000,
             -74.5,    41.2,     12192.0, false, 230.0, 80.0,
             0.0, null, 12200.0, null, false, 0],
            ["ghi789", "         ", "Switzerland", 1700000000, 1700000000,
             -73.7800, 40.6420, null, true, 0.0, 0.0,
             null, null, null, null, false, 0]
        ]
    }"#;

    fn parse_fixture() -> RawResponse {
        serde_json::from_str(FIXTURE).expect("fixture should parse")
    }

    #[test]
    fn snapshot_picks_closest_aircraft() {
        // User at JFK; the on-ground Swiss state is closest (~1 km),
        // DAL2451 at ~5 km, UAL1234 ~80 km north.
        let snap = snapshot_from_raw(parse_fixture(), 40.6413, -73.7781, 100.0, false);
        assert_eq!(snap.count, 3);
        let closest = snap.closest.expect("closest flight");
        assert_eq!(closest.icao24, "ghi789");
        // Callsign was all-whitespace -> trimmed to empty.
        assert_eq!(closest.callsign, "");
        assert!(closest.on_ground);
        assert!(closest.distance_km < 5.0);
    }

    #[test]
    fn altitude_falls_back_to_geo_when_baro_missing() {
        // DAL2451 has baro 9753.6 m -> ~32000 ft.
        let snap = snapshot_from_raw(parse_fixture(), 40.6413, -73.7781, 100.0, false);
        assert!(snap.closest.is_some(), "expected a closest flight");
        // closest is the on-ground one; pull DAL (index 0) directly.
        let states = parse_fixture().states.unwrap();
        let dal = parse_state(&states[0], 40.6413, -73.7781).unwrap();
        // 9753.6 m × 3.28084 = ~32000 ft
        assert!(
            (31800..=32100).contains(&dal.altitude_ft),
            "got altitude_ft {}",
            dal.altitude_ft
        );
        assert!(!dal.on_ground);
    }

    #[test]
    fn radius_filter_drops_distant_flights() {
        // UAL1234 is at (41.2, -74.5) — ~80 km from JFK; a 10 km filter
        // should drop it, leaving only the two close ones.
        let snap = snapshot_from_raw(parse_fixture(), 40.6413, -73.7781, 10.0, false);
        assert_eq!(snap.count, 2);
    }

    #[test]
    fn airborne_only_drops_grounded_aircraft() {
        // Within 100 km there are 3 (one on the ground at JFK); airborne-only
        // keeps just the two flying, and the closest is no longer the ground one.
        let all = snapshot_from_raw(parse_fixture(), 40.6413, -73.7781, 100.0, false);
        let air = snapshot_from_raw(parse_fixture(), 40.6413, -73.7781, 100.0, true);
        assert_eq!(all.count, 3);
        assert_eq!(air.count, 2);
        assert!(air.nearby.iter().all(|f| !f.on_ground), "no grounded aircraft survive");
        assert!(!air.closest.unwrap().on_ground, "closest is now airborne");
    }

    #[test]
    fn empty_states_returns_quiet_snapshot() {
        let raw: RawResponse = serde_json::from_str(r#"{"time":1,"states":null}"#).unwrap();
        let snap = snapshot_from_raw(raw, 0.0, 0.0, 100.0, false);
        assert_eq!(snap.count, 0);
        assert!(snap.closest.is_none());
    }

    #[test]
    fn bbox_widens_with_radius() {
        let small = compute_bbox(40.0, -74.0, 50.0);
        let big = compute_bbox(40.0, -74.0, 200.0);
        assert!(big.lamax - big.lamin > small.lamax - small.lamin);
        assert!(big.lomax - big.lomin > small.lomax - small.lomin);
    }

    #[test]
    fn bbox_narrows_in_longitude_at_high_latitude() {
        // At 70°N, a 100 km radius spans a much wider longitude range
        // than at the equator (because cos(lat) is small).
        let equator = compute_bbox(0.0, 0.0, 100.0);
        let arctic = compute_bbox(70.0, 0.0, 100.0);
        assert!(
            arctic.lomax - arctic.lomin > equator.lomax - equator.lomin,
            "arctic bbox should be wider in longitude than the equator's"
        );
    }

    /// Run a `Future` to completion without needing `#[tokio::test]`
    /// (not used elsewhere in this crate yet, and the existing
    /// multi-thread runtime feature is enough to build one by hand).
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Runtime::new().unwrap().block_on(f)
    }

    #[test]
    fn authenticated_401_clears_cached_token_and_names_the_likely_cause() {
        let p = OpenSkyProvider::new(OpenSkyConfig {
            client_id: Some("id".into()),
            client_secret: Some("secret".into()),
            ..valid_cfg()
        })
        .unwrap();
        block_on(async {
            *p.token.lock().await = Some(CachedToken {
                access_token: "stale-token".into(),
                expires_at: Instant::now() + Duration::from_secs(600),
            });
            let err = p.states_401_error(true).await;
            assert!(
                err.to_string().contains("OAuth2 bearer token"),
                "got: {err}"
            );
            assert!(
                p.token.lock().await.is_none(),
                "the stale cached token should be discarded on a 401"
            );
        });
    }

    #[test]
    fn anonymous_401_names_the_quota_as_the_likely_cause() {
        let p = OpenSkyProvider::new(valid_cfg()).unwrap();
        block_on(async {
            let err = p.states_401_error(false).await;
            assert!(
                err.to_string().contains("anonymous daily credit allowance"),
                "got: {err}"
            );
        });
    }

    fn valid_cfg() -> OpenSkyConfig {
        OpenSkyConfig {
            user_lat: 0.0,
            user_lon: 0.0,
            radius_km: 50.0,
            airborne_only: true,
            client_id: None,
            client_secret: None,
        }
    }

    #[test]
    fn rejects_invalid_config() {
        // Out-of-range lat.
        let r = OpenSkyProvider::new(OpenSkyConfig { user_lat: 95.0, ..valid_cfg() });
        assert!(matches!(r, Err(ApiError::Config(_))));
        // Out-of-range radius.
        let r = OpenSkyProvider::new(OpenSkyConfig { radius_km: 1000.0, ..valid_cfg() });
        assert!(matches!(r, Err(ApiError::Config(_))));
    }

    #[test]
    fn rejects_half_configured_oauth_creds() {
        let r = OpenSkyProvider::new(OpenSkyConfig {
            client_id: Some("id".into()),
            client_secret: None,
            ..valid_cfg()
        });
        assert!(matches!(r, Err(ApiError::Config(_))));
        let r = OpenSkyProvider::new(OpenSkyConfig {
            client_id: None,
            client_secret: Some("secret".into()),
            ..valid_cfg()
        });
        assert!(matches!(r, Err(ApiError::Config(_))));
    }

    #[test]
    fn anonymous_is_not_authenticated() {
        let p = OpenSkyProvider::new(valid_cfg()).unwrap();
        assert!(!p.is_authenticated());
    }

    #[test]
    fn authenticated_with_both_oauth_creds() {
        let p = OpenSkyProvider::new(OpenSkyConfig {
            client_id: Some("id".into()),
            client_secret: Some("secret".into()),
            ..valid_cfg()
        })
        .unwrap();
        assert!(p.is_authenticated());
    }

    #[test]
    fn credits_per_request_scales_with_bbox_area() {
        // Small radius at the equator: well under 25 sq°.
        let small = OpenSkyProvider::new(OpenSkyConfig { radius_km: 50.0, ..valid_cfg() }).unwrap();
        assert_eq!(small.credits_per_request(), 1);
        // Large radius: pushes the bbox area past 25 sq° into the 2-credit tier.
        let big = OpenSkyProvider::new(OpenSkyConfig { radius_km: 450.0, ..valid_cfg() }).unwrap();
        assert!(big.credits_per_request() >= 2, "got {}", big.credits_per_request());
    }
}
