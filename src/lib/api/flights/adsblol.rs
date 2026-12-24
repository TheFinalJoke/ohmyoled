//! adsb.lol provider — free, keyless (or free-key) community ADS-B network.
//!
//! Endpoint:
//! - `https://api.adsb.lol/v2/lat/{lat}/lon/{lon}/dist/{nm}` — aircraft
//!   within `nm` nautical miles of a point. Keyless: 500 req/day per IP.
//!   A free self-serve key (<https://www.adsb.lol/mmb>) raises that to
//!   1,000/day; a feeder key gets 7,200/day. The optional key is sent as
//!   the `x-api-key` header.
//!
//! Altitude and ground speed are already in feet/knots (the dump1090/readsb
//! convention) — unlike OpenSky, which reports meters and m/s. A grounded
//! aircraft reports `alt_baro: "ground"` (a string) instead of a number, so
//! that field needs untagged-enum parsing rather than a plain `f64`.
//!
//! The response also carries its own `dst`/`dir` (distance/bearing from the
//! query point) per aircraft, but we recompute both from `lat`/`lon`
//! ourselves via the same Haversine/bearing math as the OpenSky provider —
//! keeps the two providers numerically consistent rather than trusting
//! whatever rounding/units each upstream happens to use.

use super::model::{FlightInfo, FlightSnapshot};
use crate::api::error::ApiError;
use crate::api::http::get_json;
use crate::api::iss::{bearing_deg, haversine_km, validate_lat_lon};
use serde::Deserialize;

/// 1 nautical mile = 1.852 km (international definition).
const KM_PER_NM: f64 = 1.852;

#[derive(Debug, Clone)]
pub struct AdsbLolConfig {
    pub user_lat: f64,
    pub user_lon: f64,
    /// Search radius from the user, km. Converted to nautical miles for
    /// the query (adsb.lol's native unit).
    pub radius_km: f32,
    /// Drop aircraft reporting `alt_baro: "ground"` (parked/taxiing),
    /// keeping only airborne traffic.
    pub airborne_only: bool,
    /// Optional free/feeder key for the higher daily rate limit. `None`
    /// uses the keyless 500/day tier.
    pub api_key: Option<String>,
}

pub struct AdsbLolProvider {
    user_lat: f64,
    user_lon: f64,
    radius_km: f32,
    radius_nm: f64,
    airborne_only: bool,
    api_key: Option<String>,
}

impl AdsbLolProvider {
    pub fn new(cfg: AdsbLolConfig) -> Result<Self, ApiError> {
        validate_lat_lon("adsblol", cfg.user_lat, cfg.user_lon)?;
        if !(1.0..=500.0).contains(&cfg.radius_km) {
            return Err(ApiError::Config(format!(
                "adsblol: radius_km {} outside [1, 500]",
                cfg.radius_km
            )));
        }
        Ok(Self {
            user_lat: cfg.user_lat,
            user_lon: cfg.user_lon,
            radius_km: cfg.radius_km,
            radius_nm: cfg.radius_km as f64 / KM_PER_NM,
            airborne_only: cfg.airborne_only,
            api_key: cfg.api_key.filter(|k| !k.is_empty()),
        })
    }

    /// `true` when configured with a free/feeder key (1,000+ req/day)
    /// rather than the keyless 500/day tier.
    pub fn has_api_key(&self) -> bool {
        self.api_key.is_some()
    }

    pub async fn poll(&self) -> Result<FlightSnapshot, ApiError> {
        let url = format!(
            "https://api.adsb.lol/v2/lat/{}/lon/{}/dist/{}",
            self.user_lat, self.user_lon, self.radius_nm
        );
        let headers: Vec<(&str, &str)> = match &self.api_key {
            Some(k) => vec![("x-api-key", k.as_str())],
            None => vec![],
        };
        let raw: RawResponse = get_json(&url, &headers).await.map_err(|e| ApiError::Provider {
            provider: "adsblol",
            msg: e.to_string(),
        })?;
        Ok(snapshot_from_raw(
            raw,
            self.user_lat,
            self.user_lon,
            self.radius_km as f64,
            self.airborne_only,
        ))
    }
}

/// Pure: from a parsed adsb.lol response, build a FlightSnapshot
/// post-filtered to `radius_km` (the query already used the equivalent
/// nautical-mile radius, so this is mostly a no-op safety net for
/// rounding at the edge).
fn snapshot_from_raw(
    raw: RawResponse,
    user_lat: f64,
    user_lon: f64,
    radius_km: f64,
    airborne_only: bool,
) -> FlightSnapshot {
    let mut nearby: Vec<FlightInfo> = raw
        .ac
        .into_iter()
        .filter_map(|a| parse_aircraft(&a, user_lat, user_lon))
        .filter(|f| (f.distance_km as f64) <= radius_km)
        .filter(|f| !airborne_only || !f.on_ground)
        .collect();
    nearby.sort_by(|a, b| {
        a.distance_km
            .partial_cmp(&b.distance_km)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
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

/// Build one `FlightInfo` from a raw aircraft entry. Returns `None` for
/// entries missing lat/lon — useless for distance ranking.
fn parse_aircraft(a: &AircraftRaw, user_lat: f64, user_lon: f64) -> Option<FlightInfo> {
    let lat = a.lat?;
    let lon = a.lon?;
    let (altitude_ft, on_ground) = match &a.alt_baro {
        Some(AltBaroRaw::Value(ft)) => (ft.max(0.0).round() as u32, false),
        Some(AltBaroRaw::Ground(_)) => (0, true),
        None => (0, false),
    };
    let icao24 = a.hex.clone().unwrap_or_default();
    let callsign = a.flight.as_deref().unwrap_or("").trim().to_string();
    let ground_speed_kt = a.gs.map(|kt| kt.max(0.0).round() as u32);
    let heading_deg = a.track.map(|t| t as f32);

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
        // adsb.lol doesn't report a filed flight plan's origin country
        // (OpenSky-specific field) — left blank, same as OpenSky does for
        // entries it can't identify either.
        country: String::new(),
    })
}

/// `alt_baro` is a number (feet) when airborne, or the literal string
/// `"ground"` when parked/taxiing — readsb/dump1090's convention.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AltBaroRaw {
    Value(f64),
    // Only the variant (the literal "ground") is read, never the string
    // itself — it's just serde's one-field shape for an untagged match.
    Ground(#[allow(dead_code)] String),
}

#[derive(Debug, Deserialize)]
struct AircraftRaw {
    #[serde(default)]
    hex: Option<String>,
    #[serde(default)]
    flight: Option<String>,
    #[serde(default)]
    lat: Option<f64>,
    #[serde(default)]
    lon: Option<f64>,
    #[serde(default)]
    alt_baro: Option<AltBaroRaw>,
    #[serde(default)]
    gs: Option<f64>,
    #[serde(default)]
    track: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct RawResponse {
    #[serde(default)]
    ac: Vec<AircraftRaw>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from a real `/v2/lat/.../lon/.../dist/...` response near
    // Seattle: one airborne Delta flight, one Alaska flight on the ground
    // (string `alt_baro`), and lots of fields we don't model at all (nic,
    // rc, mlat, tisb, …) that must be silently ignored.
    const FIXTURE: &str = r#"{
        "ac": [
            {
                "hex": "a3962d",
                "type": "adsb_icao",
                "flight": "DAL925  ",
                "alt_baro": 9675,
                "alt_geom": 9275,
                "gs": 282.8,
                "track": 109.84,
                "lat": 47.938191,
                "lon": -122.530165,
                "nic": 8,
                "rc": 186,
                "dst": 29.869,
                "dir": 329.2
            },
            {
                "hex": "a46e8d",
                "type": "adsb_icao",
                "flight": "ASA822  ",
                "alt_baro": "ground",
                "alt_geom": 375,
                "gs": 43.5,
                "track": 180.0,
                "lat": 47.440086,
                "lon": -122.30801,
                "mlat": [],
                "tisb": []
            },
            {
                "hex": "noposition",
                "flight": "ZZZ000  "
            }
        ],
        "msg": "No error",
        "now": 1735000000000,
        "total": 3
    }"#;

    fn parse_fixture() -> RawResponse {
        serde_json::from_str(FIXTURE).expect("fixture should parse")
    }

    #[test]
    fn parses_real_response_shape_with_extra_fields() {
        let raw = parse_fixture();
        assert_eq!(raw.ac.len(), 3);
        assert_eq!(raw.ac[0].hex.as_deref(), Some("a3962d"));
        assert_eq!(raw.ac[0].flight.as_deref(), Some("DAL925  "));
        assert!(matches!(raw.ac[0].alt_baro, Some(AltBaroRaw::Value(v)) if v == 9675.0));
        assert!(matches!(raw.ac[1].alt_baro, Some(AltBaroRaw::Ground(_))));
    }

    #[test]
    fn ground_string_altitude_marks_on_ground_at_zero_feet() {
        let raw = parse_fixture();
        let f = parse_aircraft(&raw.ac[1], 47.6, -122.3).expect("has position");
        assert!(f.on_ground);
        assert_eq!(f.altitude_ft, 0);
    }

    #[test]
    fn numeric_altitude_is_airborne_already_in_feet_no_conversion() {
        let raw = parse_fixture();
        let f = parse_aircraft(&raw.ac[0], 47.6, -122.3).expect("has position");
        assert!(!f.on_ground);
        // adsb.lol reports feet directly — no unit conversion, unlike OpenSky.
        assert_eq!(f.altitude_ft, 9675);
        assert_eq!(f.ground_speed_kt, Some(283));
    }

    #[test]
    fn entries_without_position_are_dropped() {
        let raw = parse_fixture();
        assert!(parse_aircraft(&raw.ac[2], 47.6, -122.3).is_none());
    }

    #[test]
    fn snapshot_filters_and_sorts_by_distance() {
        let snap = snapshot_from_raw(parse_fixture(), 47.6, -122.3, 100.0, false);
        assert_eq!(snap.count, 2); // the position-less entry is dropped
        let closest = snap.closest.expect("closest flight");
        // ASA822 (47.44, -122.31) is closer to (47.6, -122.3) than DAL925 (47.94, -122.53).
        assert_eq!(closest.icao24, "a46e8d");
    }

    #[test]
    fn airborne_only_drops_grounded_aircraft() {
        let all = snapshot_from_raw(parse_fixture(), 47.6, -122.3, 100.0, false);
        let air = snapshot_from_raw(parse_fixture(), 47.6, -122.3, 100.0, true);
        assert_eq!(all.count, 2);
        assert_eq!(air.count, 1);
        assert_eq!(air.closest.unwrap().icao24, "a3962d");
    }

    #[test]
    fn radius_filter_drops_distant_flights() {
        let snap = snapshot_from_raw(parse_fixture(), 47.6, -122.3, 1.0, false);
        assert_eq!(snap.count, 0);
    }

    #[test]
    fn empty_ac_returns_quiet_snapshot() {
        let raw: RawResponse = serde_json::from_str(r#"{"ac":[],"msg":"No error","now":1,"total":0}"#).unwrap();
        let snap = snapshot_from_raw(raw, 0.0, 0.0, 100.0, false);
        assert_eq!(snap.count, 0);
        assert!(snap.closest.is_none());
    }

    fn valid_cfg() -> AdsbLolConfig {
        AdsbLolConfig {
            user_lat: 47.6,
            user_lon: -122.3,
            radius_km: 80.0,
            airborne_only: true,
            api_key: None,
        }
    }

    #[test]
    fn rejects_invalid_config() {
        let r = AdsbLolProvider::new(AdsbLolConfig { user_lat: 95.0, ..valid_cfg() });
        assert!(matches!(r, Err(ApiError::Config(_))));
        let r = AdsbLolProvider::new(AdsbLolConfig { radius_km: 1000.0, ..valid_cfg() });
        assert!(matches!(r, Err(ApiError::Config(_))));
    }

    #[test]
    fn empty_api_key_is_treated_as_keyless() {
        let p = AdsbLolProvider::new(AdsbLolConfig { api_key: Some(String::new()), ..valid_cfg() }).unwrap();
        assert!(!p.has_api_key());
    }

    #[test]
    fn nonempty_api_key_is_detected() {
        let p = AdsbLolProvider::new(AdsbLolConfig { api_key: Some("mykey".into()), ..valid_cfg() }).unwrap();
        assert!(p.has_api_key());
    }

    #[test]
    fn radius_km_converts_to_nautical_miles() {
        let p = AdsbLolProvider::new(valid_cfg()).unwrap();
        // 80 km / 1.852 ≈ 43.2 nm.
        assert!((p.radius_nm - 43.19).abs() < 0.1, "got {}", p.radius_nm);
    }
}
