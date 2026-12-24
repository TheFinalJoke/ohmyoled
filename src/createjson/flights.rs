use crate::createjson::tui::field::{FieldDef, FieldKind};
use oledlib::api::FlightsApi;
use oledlib::serde_helpers::null_string_as_none;
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FlightsOptions {
    pub run: bool,
    pub lat: f64,
    pub lon: f64,
    pub radius_km: f32,
    /// Only show airborne traffic (drop planes on the ground at nearby airports).
    #[serde(default = "default_true")]
    pub airborne_only: bool,
    #[serde(default)]
    pub api: FlightsApi,
    /// OpenSky OAuth2 client-credentials — optional; anonymous access is
    /// used when absent.
    #[serde(default, deserialize_with = "null_string_as_none")]
    pub client_id: Option<String>,
    #[serde(default, deserialize_with = "null_string_as_none")]
    pub client_secret: Option<String>,
    /// adsb.lol optional API key.
    #[serde(default, deserialize_with = "null_string_as_none")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

impl Default for FlightsOptions {
    fn default() -> Self {
        Self {
            run: true,
            lat: 40.7128,
            lon: -74.0060,
            radius_km: 80.0,
            airborne_only: true,
            api: FlightsApi::Opensky,
            client_id: None,
            client_secret: None,
            api_key: None,
            // 300s is safe under every tier's daily budget (288 req/day,
            // under even the tightest 500/day adsb.lol-keyless limit) —
            // simpler and more predictable than deferring to the
            // per-provider adaptive calc for a brand-new tile. Existing
            // configs with cache_ttl_secs left `null` still get the
            // adaptive default (see `flights::mod`'s budgeted_interval).
            cache_ttl_secs: Some(300),
        }
    }
}

/// TUI form schema. `client_id`/`client_secret` are shown only for OpenSky
/// (both optional — anonymous access is used when absent); `api_key` only
/// for adsb.lol (also optional — raises the keyless rate limit).
pub fn fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new(
            "lat",
            "Latitude",
            "Degrees, -90..90.",
            FieldKind::Float {
                default: 40.7128,
                min: -90.0,
                max: 90.0,
            },
        ),
        FieldDef::new(
            "lon",
            "Longitude",
            "Degrees, -180..180.",
            FieldKind::Float {
                default: -74.0060,
                min: -180.0,
                max: 180.0,
            },
        ),
        FieldDef::new(
            "radius_km",
            "Search radius (km)",
            "1..500.",
            FieldKind::Float {
                default: 80.0,
                min: 1.0,
                max: 500.0,
            },
        ),
        FieldDef::new(
            "airborne_only",
            "Airborne only",
            "Skip planes parked at nearby airports.",
            FieldKind::Bool { default: true },
        ),
        FieldDef::new(
            "api",
            "Provider",
            "OpenSky (anonymous or registered) or adsb.lol (keyless or free key).",
            FieldKind::Enum {
                default: "opensky",
                choices: &[
                    ("opensky", "OpenSky Network — 400 credits/day anon, 4,000 registered"),
                    ("adsblol", "adsb.lol — 500 req/day keyless, 1,000 with a free key"),
                ],
            },
        ),
        FieldDef::new(
            "client_id",
            "OpenSky client ID",
            "Optional — from the OpenSky account page. Raises the daily limit from 400 to 4,000 credits. Leave blank for anonymous access.",
            FieldKind::OptionalText { default: "" },
        )
        .when(|f| f.enum_slug("api") == Some("opensky")),
        FieldDef::new(
            "client_secret",
            "OpenSky client secret",
            "Paired with the client ID above; both must be set together, or both left blank.",
            FieldKind::OptionalText { default: "" },
        )
        .when(|f| f.enum_slug("api") == Some("opensky")),
        FieldDef::new(
            "api_key",
            "adsb.lol API key",
            "Optional — self-serve at https://www.adsb.lol/mmb. Raises the daily limit from 500 to 1,000 requests. Leave blank for keyless access.",
            FieldKind::OptionalText { default: "" },
        )
        .when(|f| f.enum_slug("api") == Some("adsblol")),
        FieldDef::new(
            "cache_ttl_secs",
            "Cache TTL (secs)",
            super::CACHE_TTL_HELP,
            // 300s is safe under every provider/auth tier's daily budget —
            // starts a fresh tile here instead of deferring to the
            // per-provider adaptive calc (see flights::mod::budgeted_interval).
            FieldKind::CacheTtl { default_secs: Some(300) },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use crate::createjson::tui::field::{FieldValue, Form};
    use crate::createjson::tui::form_module;

    fn set_enum(form: &mut Form, idx: usize, sel: usize) {
        if let FieldValue::Enum(s) = &mut form.values[idx] {
            *s = sel;
        }
    }

    fn set_text(form: &mut Form, idx: usize, text: &str) {
        form.values[idx] = FieldValue::Input(tui_input::Input::new(text.into()));
    }

    /// Field order from `fields()`: lat=0, lon=1, radius_km=2,
    /// airborne_only=3, api=4, client_id=5, client_secret=6, api_key=7,
    /// cache_ttl_secs=8.
    const API: usize = 4;
    const CLIENT_ID: usize = 5;
    const CLIENT_SECRET: usize = 6;
    const API_KEY: usize = 7;

    #[test]
    fn default_opensky_tile_has_300s_ttl_and_no_auth() {
        let form = form_module::default_form("flights");
        let v = form_module::section_to_value("flights", &form).unwrap();
        assert_eq!(v["api"], serde_json::json!("opensky"));
        assert_eq!(v["cache_ttl_secs"], serde_json::json!(300));
        assert!(v["client_id"].is_null());
        assert!(v["client_secret"].is_null());
        assert!(v["api_key"].is_null());
    }

    #[test]
    fn opensky_with_both_oauth_creds_round_trips() {
        let mut form = form_module::default_form("flights");
        set_text(&mut form, CLIENT_ID, "my-client-id");
        set_text(&mut form, CLIENT_SECRET, "my-client-secret");
        let v = form_module::section_to_value("flights", &form).unwrap();
        assert_eq!(v["client_id"], serde_json::json!("my-client-id"));
        assert_eq!(v["client_secret"], serde_json::json!("my-client-secret"));
        // adsb.lol's key stays null — it's irrelevant for this provider.
        assert!(v["api_key"].is_null());
    }

    #[test]
    fn switching_to_adsblol_drops_opensky_creds_even_if_previously_typed() {
        let mut form = form_module::default_form("flights");
        // Type OpenSky creds while still on the opensky provider…
        set_text(&mut form, CLIENT_ID, "leftover-id");
        set_text(&mut form, CLIENT_SECRET, "leftover-secret");
        // …then switch to adsb.lol (index 1 in the api enum's choices) and
        // set its key instead.
        set_enum(&mut form, API, 1);
        set_text(&mut form, API_KEY, "adsblol-key");
        let v = form_module::section_to_value("flights", &form).unwrap();
        assert_eq!(v["api"], serde_json::json!("adsblol"));
        assert_eq!(v["api_key"], serde_json::json!("adsblol-key"));
        // Canonicalized through FlightsOptions: hidden optionals for the
        // provider that's no longer selected become null, same as weather's
        // api_key/city behavior when their provider/mode isn't active.
        assert!(v["client_id"].is_null(), "stale opensky client_id should not survive the switch");
        assert!(v["client_secret"].is_null(), "stale opensky client_secret should not survive the switch");
    }

    #[test]
    fn explicit_cache_ttl_override_round_trips() {
        let mut form = form_module::default_form("flights");
        let ttl_idx = form.defs.iter().position(|d| d.id == "cache_ttl_secs").unwrap();
        set_text(&mut form, ttl_idx, "60");
        let v = form_module::section_to_value("flights", &form).unwrap();
        assert_eq!(v["cache_ttl_secs"], serde_json::json!(60));
    }
}
