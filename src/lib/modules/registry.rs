//! Module registration site.
//!
//! Each enabled section of the config is mapped to one or more
//! `Module<Collector, Renderer>` pairs here. **This is the one-line edit
//! when adding a new API.**
//!
//! Every section can be either a single object (legacy) or an array:
//!
//! ```json
//! "sport": { "run": true, "sport": "basketball", ... }
//! "sport": [
//!   { "run": true, "sport": "basketball", "team_logo": { ... } },
//!   { "run": true, "sport": "hockey",     "team_logo": { ... } },
//!   { "run": true, "sport": "golf",       "tour": "pga" },
//!   { "run": true, "sport": "f1" }
//! ]
//! ```
//!
//! Sport entries are discriminated by their inner `"sport"` field: the team
//! sports (`basketball`/`baseball`/`football`/`hockey`) take a `team_logo`;
//! `golf` takes an optional `tour`; `f1` takes nothing extra.

use crate::api::f1::F1Collector;
use crate::api::golf::{GolfCollector, GolfTour};
use crate::api::aurora::swpc::SwpcConfig;
use crate::api::aurora::AuroraCollector;
use crate::api::flights::adsblol::AdsbLolConfig;
use crate::api::flights::opensky::OpenSkyConfig;
use crate::api::flights::FlightsCollector;
use crate::api::hass::rest::RestConfig as HassRestConfig;
use crate::api::hass::HassCollector;
use crate::api::launch::lldev::LldevConfig;
use crate::api::launch::LaunchCollector;
use crate::api::pihole::v5::V5Config as PiholeV5Config;
use crate::api::pihole::PiholeCollector;
use crate::api::iss::wheretheiss::WhereTheIssConfig;
use crate::api::iss::IssCollector;
use crate::api::quake::model::QuakeFeed;
use crate::api::quake::usgs::UsgsConfig;
use crate::api::quake::QuakeCollector;
use crate::api::sport::espn::EspnConfig;
use crate::api::sport::model::SportKind;
use crate::api::sport::SportCollector;
use crate::api::stock::coingecko::CoingeckoConfig;
use crate::api::stock::finnhub::FinnhubConfig;
use crate::api::stock::yahoo::YahooConfig;
use crate::api::stock::{StockCollector, StockHistoryCollector};
use crate::api::weather::accuweather::AccuWeatherConfig;
use crate::api::weather::nws::NwsConfig;
use crate::api::weather::openweather::OpenWeatherConfig;
use crate::api::weather::pirate::PirateWeatherConfig;
use crate::api::weather::WeatherCollector;
use crate::api::{FlightsApi, StockApi, WeatherApi};
use crate::matrix::f1::F1Matrix;
use crate::matrix::golf::GolfMatrix;
use crate::matrix::aurora::AuroraMatrix;
use crate::matrix::flights::FlightsMatrix;
use crate::matrix::hass::{HassDisplay, HassDisplayMode, HassMatrix};
use crate::matrix::iss::IssMatrix;
use crate::matrix::launch::LaunchMatrix;
use crate::matrix::pihole::PiholeMatrix;
use crate::matrix::quake::QuakeMatrix;
use crate::matrix::sport::SportMatrix;
use crate::matrix::stock::StockMatrix;
use crate::matrix::stock_chart::StockChartMatrix;
use crate::matrix::time::{TimeCollector, TimeMatrix};
use crate::matrix::weather::WeatherMatrix;
use crate::matrix::eink::{
    EinkAuroraMatrix, EinkF1Matrix, EinkFlightsMatrix, EinkGolfMatrix, EinkHassMatrix, EinkIssMatrix,
    EinkLaunchMatrix, EinkPiholeMatrix, EinkQuakeMatrix, EinkSportMatrix, EinkStockChartMatrix,
    EinkStockMatrix, EinkTimeMatrix, EinkWeatherMatrix,
};
use crate::matrix::eink_renderer::EinkRenderer;
use crate::modules::eink_module::{DynEinkModule, EinkModule};
use crate::modules::{DynModule, Module};
use crate::serde_helpers::one_or_many;
use serde::Deserialize;

/// Subset of the on-disk config the registry cares about.
///
/// Every section is a `Vec<_>` — `one_or_many` makes both `"sport": {...}` and
/// `"sport": [{...}, {...}]` parse cleanly.
#[derive(Debug, Deserialize, Default)]
pub struct RegistryConfig {
    #[serde(default, deserialize_with = "one_or_many")]
    pub time: Vec<TimeSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub weather: Vec<WeatherSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub stock: Vec<StockSection>,
    /// Team sports + golf + F1 all live here, discriminated by the `"sport"`
    /// field of each entry.
    #[serde(default, deserialize_with = "one_or_many")]
    pub sport: Vec<SportSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub iss: Vec<IssSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub quake: Vec<QuakeSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub aurora: Vec<AuroraSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub flights: Vec<FlightsSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub launch: Vec<LaunchSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub hass: Vec<HassSection>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub pihole: Vec<PiholeSection>,
}

#[derive(Debug, Deserialize)]
pub struct TimeSection {
    pub run: bool,
    pub color: (u8, u8, u8),
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub time_format: Option<String>,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub timezone: Option<String>,
    /// Seconds between background polls. `0` ⇒ inline poll every
    /// render cycle (slow but always fresh). Omitted ⇒ use the
    /// collector's default `refresh_interval()`.
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct WeatherSection {
    pub run: bool,
    pub api: WeatherApi,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub current_location: bool,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub city: Option<String>,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub weather_format: Option<String>,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub current_location_api_key: Option<String>,
    #[serde(default)]
    pub animation: crate::matrix::weather::WeatherAnimationMode,
    /// Seconds between background polls. `0` ⇒ inline poll. Omitted ⇒
    /// use the collector default.
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct IssSection {
    pub run: bool,
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct QuakeSection {
    pub run: bool,
    #[serde(default)]
    pub feed: QuakeFeed,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct AuroraSection {
    pub run: bool,
    /// Kp value at which the "AURORA LIKELY" banner appears. Defaults to
    /// 5 — NOAA's G1 minor-storm threshold and the value above which
    /// mid-latitude observers can typically see aurora.
    #[serde(default = "default_aurora_threshold")]
    pub alert_threshold: u8,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

fn default_aurora_threshold() -> u8 {
    5
}

#[derive(Debug, Deserialize)]
pub struct FlightsSection {
    pub run: bool,
    pub lat: f64,
    pub lon: f64,
    /// Search radius from `(lat, lon)`, in km. Larger radius = larger
    /// bbox query = more credits/req against OpenSky's anonymous tier
    /// (adsb.lol's cost is flat, independent of radius).
    #[serde(default = "default_flights_radius_km")]
    pub radius_km: f32,
    /// Only show airborne traffic — drop aircraft parked/taxiing at a nearby
    /// airport. Defaults to `true`. Set `false` to include ground traffic.
    #[serde(default = "default_true")]
    pub airborne_only: bool,
    /// Which provider to poll. Defaults to `opensky`.
    #[serde(default)]
    pub api: FlightsApi,
    /// OpenSky OAuth2 client-credentials (ignored for `api: adsblol`).
    /// Create API client credentials on the OpenSky account page. Both
    /// must be set together, or both omitted for anonymous access
    /// (400 credits/day vs 4,000 authenticated).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub client_id: Option<String>,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub client_secret: Option<String>,
    /// adsb.lol optional API key (ignored for `api: opensky`). Raises the
    /// keyless 500/day limit to 1,000/day. Self-serve at
    /// <https://www.adsb.lol/mmb>.
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

fn default_true() -> bool {
    true
}

fn default_flights_radius_km() -> f32 {
    80.0
}

#[derive(Debug, Deserialize)]
pub struct LaunchSection {
    pub run: bool,
    /// Case-insensitive substring whitelist applied to LL2's
    /// `launch_service_provider.name`. Empty (the default) = show every
    /// upcoming launch regardless of provider.
    #[serde(default)]
    pub agency_filter: Vec<String>,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct HassSection {
    pub run: bool,
    /// Base URL of the HASS instance, e.g. `http://homeassistant.local:8123`.
    pub base_url: String,
    /// HASS long-lived access token (Profile → Security → Long-Lived
    /// Access Tokens). Sent as a `Bearer` header.
    pub token: String,
    /// Entity id, e.g. `sensor.kitchen_temp`.
    pub entity_id: String,
    /// Optional display label override. Falls back to HASS's
    /// `attributes.friendly_name`, then the bare entity id.
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub label: Option<String>,
    /// State string (case-insensitive) that flips the color from
    /// `nominal_color` to `alarm_color`. Useful for binary entities
    /// where one state is interesting (e.g. `"open"`, `"on"`).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub alarm_state: Option<String>,
    /// RGB color for the default state row. Defaults to sage green.
    #[serde(default = "default_hass_nominal_color")]
    pub nominal_color: (u8, u8, u8),
    /// RGB color for the alarm state row. Defaults to red.
    #[serde(default = "default_hass_alarm_color")]
    pub alarm_color: (u8, u8, u8),
    /// Which layout to use: `"state"` (default), `"historical"`, or
    /// `"graph"`. Historical and graph fall back to state for
    /// non-numeric entities or until history has been fetched.
    #[serde(default)]
    pub display_mode: HassDisplayMode,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

fn default_hass_nominal_color() -> (u8, u8, u8) {
    (120, 220, 120)
}

fn default_hass_alarm_color() -> (u8, u8, u8) {
    (255, 60, 60)
}

#[derive(Debug, Deserialize)]
pub struct PiholeSection {
    pub run: bool,
    /// Pi-hole base URL (no trailing slash needed), e.g. `http://pi.hole`.
    pub base_url: String,
    /// Optional v5 admin token (SHA-256 from Settings → API/Web
    /// interface → Show API token). `null`/omitted = unauth.
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub token: Option<String>,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct StockSection {
    pub run: bool,
    pub api: StockApi,
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub api_key: Option<String>,
    pub symbol: String,
    /// When true, also build a `stock_chart` tile (historical 1D/1M/1Y
    /// line graph) alongside this entry's live tile. Defaults to false
    /// to preserve existing configs unchanged. For Finnhub-style
    /// equity tickers the chart is sourced from Yahoo Finance (the
    /// only free historical option); CoinGecko entries pull the chart
    /// from CoinGecko's own `/market_chart` endpoint.
    #[serde(default)]
    pub chart: bool,
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

/// One entry in the `sport` array. The `sport` field selects which renderer
/// to instantiate; remaining fields are variant-specific.
#[derive(Debug, Deserialize)]
#[serde(tag = "sport", rename_all = "lowercase")]
pub enum SportSection {
    Basketball {
        run: bool,
        team_logo: crate::teams::Logo,
        /// Days after off-season starts to keep showing results (team crest
        /// and "OFFSEASON" card) instead of skipping the slot. 0 skips
        /// immediately; defaults to 7 (a week after the last game).
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
    Baseball {
        run: bool,
        team_logo: crate::teams::Logo,
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
    Football {
        run: bool,
        team_logo: crate::teams::Logo,
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
    Hockey {
        run: bool,
        team_logo: crate::teams::Logo,
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
    Golf {
        run: bool,
        #[serde(default = "default_golf_tour")]
        tour: GolfTour,
        /// Days after off-season starts to keep showing an "OFFSEASON" card
        /// between tournaments instead of skipping the slot. 0 skips
        /// immediately; defaults to 7.
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
    F1 {
        run: bool,
        /// Days after off-season starts to keep showing the
        /// reigning-champion / "OFFSEASON" card instead of skipping the
        /// slot. 0 skips immediately; defaults to 7.
        #[serde(default = "default_offseason_display_days")]
        offseason_display_days: u64,
        #[serde(default)]
        cache_ttl_secs: Option<u64>,
    },
}

impl SportSection {
    fn run(&self) -> bool {
        match self {
            Self::Basketball { run, .. }
            | Self::Baseball { run, .. }
            | Self::Football { run, .. }
            | Self::Hockey { run, .. }
            | Self::Golf { run, .. }
            | Self::F1 { run, .. } => *run,
        }
    }

    fn cache_ttl_secs(&self) -> Option<u64> {
        match self {
            Self::Basketball { cache_ttl_secs, .. }
            | Self::Baseball { cache_ttl_secs, .. }
            | Self::Football { cache_ttl_secs, .. }
            | Self::Hockey { cache_ttl_secs, .. }
            | Self::Golf { cache_ttl_secs, .. }
            | Self::F1 { cache_ttl_secs, .. } => *cache_ttl_secs,
        }
    }

    fn offseason_display_days(&self) -> u64 {
        match self {
            Self::Basketball { offseason_display_days, .. }
            | Self::Baseball { offseason_display_days, .. }
            | Self::Football { offseason_display_days, .. }
            | Self::Hockey { offseason_display_days, .. }
            | Self::Golf { offseason_display_days, .. }
            | Self::F1 { offseason_display_days, .. } => *offseason_display_days,
        }
    }
}

fn default_golf_tour() -> GolfTour {
    GolfTour::Pga
}

/// Default for `offseason_display_days` on every sport/golf/f1 section — a
/// week after the last game/tournament/race before the slot goes fully quiet.
fn default_offseason_display_days() -> u64 {
    7
}

/// Build the active `Vec<Box<dyn DynModule>>` from a parsed config.
///
/// Modules whose `run` flag is false are skipped. Order in the returned vec
/// matches the order modules will rotate through the panel.
pub async fn build(cfg: &RegistryConfig) -> Vec<Box<dyn DynModule>> {
    let mut modules: Vec<Box<dyn DynModule>> = Vec::new();
    tracing::debug!(
        "registry: parsed sections — time={} weather={} stock={} sport={} iss={} quake={} aurora={} flights={} launch={} hass={} pihole={}",
        cfg.time.len(),
        cfg.weather.len(),
        cfg.stock.len(),
        cfg.sport.len(),
        cfg.iss.len(),
        cfg.quake.len(),
        cfg.aurora.len(),
        cfg.flights.len(),
        cfg.launch.len(),
        cfg.hass.len(),
        cfg.pihole.len()
    );

    for t in cfg.time.iter().filter(|t| t.run) {
        match build_time(t).await {
            Ok(m) => {
                tracing::info!("registry: time loaded (color={:?})", t.color);
                modules.push(m);
            }
            Err(e) => tracing::error!("time: skipping module: {e}"),
        }
    }
    for w in cfg.weather.iter().filter(|w| w.run) {
        match build_weather(w).await {
            Ok(m) => {
                tracing::info!(
                    "registry: weather loaded (provider={}, current_location={})",
                    w.api.get_api(),
                    w.current_location
                );
                modules.push(m);
            }
            Err(e) => tracing::error!("weather: skipping module: {e}"),
        }
    }
    for s in cfg.stock.iter().filter(|s| s.run) {
        match build_stock(s).await {
            Ok(m) => {
                tracing::info!("registry: stock loaded ({} via {})", s.symbol, s.api.get_api());
                modules.push(m);
            }
            Err(e) => tracing::error!("stock: skipping module: {e}"),
        }
        if s.chart {
            match build_stock_chart(s).await {
                Ok(m) => {
                    tracing::info!("registry: stock_chart loaded ({})", s.symbol);
                    modules.push(m);
                }
                Err(e) => tracing::error!("stock_chart: skipping module ({}): {e}", s.symbol),
            }
        }
    }
    for s in cfg.sport.iter().filter(|s| s.run()) {
        match build_sport(s).await {
            Ok(m) => {
                tracing::info!("registry: sport loaded ({})", describe_sport(s));
                modules.push(m);
            }
            Err(e) => tracing::error!("sport: skipping module: {e}"),
        }
    }
    for s in cfg.iss.iter().filter(|s| s.run) {
        match build_iss(s).await {
            Ok(m) => {
                tracing::info!("registry: iss loaded (lat={}, lon={})", s.lat, s.lon);
                modules.push(m);
            }
            Err(e) => tracing::error!("iss: skipping module: {e}"),
        }
    }
    for s in cfg.quake.iter().filter(|s| s.run) {
        match build_quake(s).await {
            Ok(m) => {
                tracing::info!("registry: quake loaded (feed={})", s.feed.slug());
                modules.push(m);
            }
            Err(e) => tracing::error!("quake: skipping module: {e}"),
        }
    }
    for s in cfg.aurora.iter().filter(|s| s.run) {
        match build_aurora(s).await {
            Ok(m) => {
                tracing::info!("registry: aurora loaded (threshold={})", s.alert_threshold);
                modules.push(m);
            }
            Err(e) => tracing::error!("aurora: skipping module: {e}"),
        }
    }
    for s in cfg.flights.iter().filter(|s| s.run) {
        match build_flights(s).await {
            Ok(m) => {
                tracing::info!(
                    "registry: flights loaded (provider={}, lat={}, lon={}, radius_km={})",
                    s.api.get_api(), s.lat, s.lon, s.radius_km
                );
                modules.push(m);
            }
            Err(e) => tracing::error!("flights: skipping module: {e}"),
        }
    }
    for s in cfg.launch.iter().filter(|s| s.run) {
        match build_launch(s).await {
            Ok(m) => {
                tracing::info!(
                    "registry: launch loaded (agency_filter={:?})",
                    s.agency_filter
                );
                modules.push(m);
            }
            Err(e) => tracing::error!("launch: skipping module: {e}"),
        }
    }
    for s in cfg.hass.iter().filter(|s| s.run) {
        match build_hass(s).await {
            Ok(m) => {
                tracing::info!(
                    "registry: hass loaded (entity_id={}, label={:?}, alarm_state={:?})",
                    s.entity_id, s.label, s.alarm_state
                );
                modules.push(m);
            }
            Err(e) => tracing::error!("hass: skipping module: {e}"),
        }
    }
    for s in cfg.pihole.iter().filter(|s| s.run) {
        match build_pihole(s).await {
            Ok(m) => {
                tracing::info!(
                    "registry: pihole loaded (base_url={}, token={})",
                    s.base_url,
                    if s.token.is_some() { "present" } else { "none" }
                );
                modules.push(m);
            }
            Err(e) => tracing::error!("pihole: skipping module: {e}"),
        }
    }

    modules
}

fn describe_sport(s: &SportSection) -> String {
    match s {
        SportSection::Basketball { team_logo, .. } => format!("basketball: {}", team_logo.name),
        SportSection::Baseball { team_logo, .. } => format!("baseball: {}", team_logo.name),
        SportSection::Football { team_logo, .. } => format!("football: {}", team_logo.name),
        SportSection::Hockey { team_logo, .. } => format!("hockey: {}", team_logo.name),
        SportSection::Golf { tour, .. } => format!("golf: {tour:?}"),
        SportSection::F1 { .. } => "f1".to_string(),
    }
}

async fn build_time(t: &TimeSection) -> Result<Box<dyn DynModule>, String> {
    let color = ohmyoled_matrix::Color::new(t.color.0, t.color.1, t.color.2);
    let renderer = TimeMatrix::new_async(color, None)
        .await
        .map_err(|e| format!("font: {e}"))?;
    Ok(module_with_ttl(TimeCollector::new(), renderer, t.cache_ttl_secs))
}

/// Build a `WeatherCollector` from a section's provider + credentials.
/// Shared by the LED ([`build_weather`]) and e-paper ([`build_eink_weather`])
/// tiles so both gather data the same way.
fn weather_collector(w: &WeatherSection) -> Result<WeatherCollector, String> {
    let units = w
        .weather_format
        .clone()
        .unwrap_or_else(|| "imperial".to_string());
    let require_key = |provider: &'static str| -> Result<String, String> {
        w.api_key
            .clone()
            .ok_or_else(|| format!("{provider}: api_key missing"))
    };
    let collector = match w.api {
        WeatherApi::Openweather => WeatherCollector::from_openweather(OpenWeatherConfig {
            api_key: require_key("openweather")?,
            units: units.clone(),
            use_current_location: w.current_location,
            ipinfo_token: w.current_location_api_key.clone(),
            city: w.city.clone(),
        })
        .map_err(|e| e.to_string())?,
        WeatherApi::Nws => WeatherCollector::from_nws(NwsConfig {
            ipinfo_token: w.current_location_api_key.clone(),
        }),
        WeatherApi::Accuweather => WeatherCollector::from_accuweather(AccuWeatherConfig {
            api_key: require_key("accuweather")?,
            units: units.clone(),
            use_current_location: w.current_location,
            ipinfo_token: w.current_location_api_key.clone(),
        })
        .map_err(|e| e.to_string())?,
        WeatherApi::Pirate => WeatherCollector::from_pirate(PirateWeatherConfig {
            api_key: require_key("pirate")?,
            units,
            use_current_location: w.current_location,
            ipinfo_token: w.current_location_api_key.clone(),
        })
        .map_err(|e| e.to_string())?,
    };
    Ok(collector)
}

async fn build_weather(w: &WeatherSection) -> Result<Box<dyn DynModule>, String> {
    let collector = weather_collector(w)?;
    let renderer = WeatherMatrix::new_with_animation_async(w.animation)
        .await
        .map_err(|e| format!("weather fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, w.cache_ttl_secs))
}

/// Build a `StockHistoryCollector` from a stock section's provider. Shared by
/// the chart-mode tile ([`build_stock_chart`]) and the e-ink stock tiles
/// ([`build_eink_stock`], [`build_eink_stock_chart`]) — all three need the
/// same intraday history regardless of `api_key` (Finnhub's own `/candle`
/// endpoint is paid-tier only, so Finnhub-provider sections fall back to
/// Yahoo for history; CoinGecko sections use CoinGecko's own history endpoint).
fn stock_history_collector(s: &StockSection) -> Result<StockHistoryCollector, String> {
    match s.api {
        StockApi::Finnhub => StockHistoryCollector::from_yahoo(YahooConfig {
            symbol: s.symbol.clone(),
        })
        .map_err(|e| e.to_string()),
        StockApi::Coingecko => StockHistoryCollector::from_coingecko(CoingeckoConfig {
            coin_id: s.symbol.clone(),
        })
        .map_err(|e| e.to_string()),
    }
}

/// Build the chart-mode (historical) module for one stock entry. For
/// Finnhub-style configs the chart source is always Yahoo (Finnhub's
/// `/candle` is paid-tier only); for CoinGecko configs the chart is
/// sourced from CoinGecko's own `/market_chart` endpoint so the same
/// provider stays in use across both tiles.
async fn build_stock_chart(s: &StockSection) -> Result<Box<dyn DynModule>, String> {
    let collector = stock_history_collector(s)?;
    let renderer = StockChartMatrix::new_async()
        .await
        .map_err(|e| format!("stock_chart fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_stock(s: &StockSection) -> Result<Box<dyn DynModule>, String> {
    let collector = match s.api {
        StockApi::Finnhub => {
            let api_key = s
                .api_key
                .clone()
                .ok_or_else(|| "stock: api_key missing".to_string())?;
            StockCollector::from_finnhub(FinnhubConfig {
                api_key,
                symbol: s.symbol.clone(),
            })
            .map_err(|e| e.to_string())?
        }
        // CoinGecko's public tier is unauthenticated — `api_key` in the
        // config is ignored. `symbol` carries the coin id (e.g. "bitcoin").
        StockApi::Coingecko => StockCollector::from_coingecko(CoingeckoConfig {
            coin_id: s.symbol.clone(),
        })
        .map_err(|e| e.to_string())?,
    };
    let renderer = StockMatrix::new_async()
        .await
        .map_err(|e| format!("stock fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_sport(s: &SportSection) -> Result<Box<dyn DynModule>, String> {
    let ttl = s.cache_ttl_secs();
    let offseason_days = s.offseason_display_days();
    match s {
        SportSection::Basketball { team_logo, .. } => {
            build_team_sport(SportKind::Basketball, team_logo, offseason_days, ttl).await
        }
        SportSection::Baseball { team_logo, .. } => {
            build_team_sport(SportKind::Baseball, team_logo, offseason_days, ttl).await
        }
        SportSection::Football { team_logo, .. } => {
            build_team_sport(SportKind::Football, team_logo, offseason_days, ttl).await
        }
        SportSection::Hockey { team_logo, .. } => {
            build_team_sport(SportKind::Hockey, team_logo, offseason_days, ttl).await
        }
        SportSection::Golf { tour, .. } => {
            let collector = GolfCollector::from_espn(*tour);
            let renderer = GolfMatrix::new_async()
                .await
                .map_err(|e| format!("golf fonts: {e}"))?
                .with_offseason_days(offseason_days);
            Ok(module_with_ttl(collector, renderer, ttl))
        }
        SportSection::F1 { .. } => {
            let collector = F1Collector::from_jolpica();
            let renderer = F1Matrix::new_async()
                .await
                .map_err(|e| format!("f1 fonts: {e}"))?
                .with_offseason_days(offseason_days);
            Ok(module_with_ttl(collector, renderer, ttl))
        }
    }
}

/// Build an `IssCollector` from a section's user location. Shared by the LED
/// ([`build_iss`]) and e-paper ([`build_eink_iss`]) tiles.
fn iss_collector(s: &IssSection) -> Result<IssCollector, String> {
    IssCollector::from_wheretheiss(WhereTheIssConfig {
        user_lat: s.lat,
        user_lon: s.lon,
    })
    .map_err(|e| e.to_string())
}

async fn build_iss(s: &IssSection) -> Result<Box<dyn DynModule>, String> {
    let collector = iss_collector(s)?;
    let renderer = IssMatrix::new_async()
        .await
        .map_err(|e| format!("iss fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `QuakeCollector` from a section's feed selection. Shared by the
/// LED ([`build_quake`]) and e-paper ([`build_eink_quake`]) tiles.
fn quake_collector(s: &QuakeSection) -> Result<QuakeCollector, String> {
    QuakeCollector::from_usgs(UsgsConfig { feed: s.feed }).map_err(|e| e.to_string())
}

async fn build_quake(s: &QuakeSection) -> Result<Box<dyn DynModule>, String> {
    let collector = quake_collector(s)?;
    let renderer = QuakeMatrix::new_async()
        .await
        .map_err(|e| format!("quake fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build an `AuroraCollector` from a section's alert threshold. Shared by
/// the LED ([`build_aurora`]) and e-paper ([`build_eink_aurora`]) tiles.
fn aurora_collector(s: &AuroraSection) -> Result<AuroraCollector, String> {
    AuroraCollector::from_swpc(SwpcConfig {
        alert_threshold: s.alert_threshold,
    })
    .map_err(|e| e.to_string())
}

async fn build_aurora(s: &AuroraSection) -> Result<Box<dyn DynModule>, String> {
    let collector = aurora_collector(s)?;
    let renderer = AuroraMatrix::new_async()
        .await
        .map_err(|e| format!("aurora fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `FlightsCollector` from a section's location + radius. Shared by
/// the LED ([`build_flights`]) and e-paper ([`build_eink_flights`]) tiles.
fn flights_collector(s: &FlightsSection) -> Result<FlightsCollector, String> {
    match s.api {
        FlightsApi::Opensky => FlightsCollector::from_opensky(OpenSkyConfig {
            user_lat: s.lat,
            user_lon: s.lon,
            radius_km: s.radius_km,
            airborne_only: s.airborne_only,
            client_id: s.client_id.clone(),
            client_secret: s.client_secret.clone(),
        }),
        FlightsApi::Adsblol => FlightsCollector::from_adsblol(AdsbLolConfig {
            user_lat: s.lat,
            user_lon: s.lon,
            radius_km: s.radius_km,
            airborne_only: s.airborne_only,
            api_key: s.api_key.clone(),
        }),
    }
    .map_err(|e| e.to_string())
}

async fn build_flights(s: &FlightsSection) -> Result<Box<dyn DynModule>, String> {
    let collector = flights_collector(s)?;
    let renderer = FlightsMatrix::new_async()
        .await
        .map_err(|e| format!("flights fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `LaunchCollector` from a section's agency filter. Shared by the
/// LED ([`build_launch`]) and e-paper ([`build_eink_launch`]) tiles.
fn launch_collector(s: &LaunchSection) -> Result<LaunchCollector, String> {
    LaunchCollector::from_lldev(LldevConfig {
        agency_filter: s.agency_filter.clone(),
    })
    .map_err(|e| e.to_string())
}

async fn build_launch(s: &LaunchSection) -> Result<Box<dyn DynModule>, String> {
    let collector = launch_collector(s)?;
    let renderer = LaunchMatrix::new_async()
        .await
        .map_err(|e| format!("launch fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `HassCollector` from a section's connection details. Shared by
/// the LED ([`build_hass`]) and e-paper ([`build_eink_hass`]) tiles.
fn hass_collector(s: &HassSection) -> Result<HassCollector, String> {
    HassCollector::from_rest(HassRestConfig {
        base_url: s.base_url.clone(),
        token: s.token.clone(),
        entity_id: s.entity_id.clone(),
        label_override: s.label.clone(),
    })
    .map_err(|e| e.to_string())
}

/// Build the `HassDisplay` (colors + alarm state + mode) shared by both
/// hass tiles — same config fields, same `Color::new` conversion.
fn hass_display(s: &HassSection) -> HassDisplay {
    HassDisplay {
        nominal_color: ohmyoled_matrix::Color::new(s.nominal_color.0, s.nominal_color.1, s.nominal_color.2),
        alarm_color: ohmyoled_matrix::Color::new(s.alarm_color.0, s.alarm_color.1, s.alarm_color.2),
        alarm_state: s.alarm_state.clone(),
        mode: s.display_mode,
    }
}

async fn build_hass(s: &HassSection) -> Result<Box<dyn DynModule>, String> {
    let collector = hass_collector(s)?;
    let display = hass_display(s);
    let renderer = HassMatrix::with_fonts_async(
        crate::matrix::hass::HassFonts::default(),
        display,
    )
    .await
    .map_err(|e| format!("hass fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `PiholeCollector` from a section's connection details. Shared by
/// the LED ([`build_pihole`]) and e-paper ([`build_eink_pihole`]) tiles.
fn pihole_collector(s: &PiholeSection) -> Result<PiholeCollector, String> {
    PiholeCollector::from_v5(PiholeV5Config {
        base_url: s.base_url.clone(),
        token: s.token.clone(),
    })
    .map_err(|e| e.to_string())
}

async fn build_pihole(s: &PiholeSection) -> Result<Box<dyn DynModule>, String> {
    let collector = pihole_collector(s)?;
    let renderer = PiholeMatrix::new_async()
        .await
        .map_err(|e| format!("pihole fonts: {e}"))?;
    Ok(module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// Build a `SportCollector` for one team. Shared by the LED
/// ([`build_team_sport`]) and e-paper ([`build_eink_team_sport`]) tiles.
fn team_sport_collector(kind: SportKind, team_logo: &crate::teams::Logo) -> SportCollector {
    SportCollector::from_espn(EspnConfig {
        sport: kind,
        team_name: team_logo.name.clone(),
        team_abbreviation: team_logo.shorthand.clone(),
    })
}

async fn build_team_sport(
    kind: SportKind,
    team_logo: &crate::teams::Logo,
    offseason_display_days: u64,
    cache_ttl_secs: Option<u64>,
) -> Result<Box<dyn DynModule>, String> {
    let collector = team_sport_collector(kind, team_logo);
    // The off-season card draws the team crest, but off-season payloads carry
    // no game (hence no per-side logo URL), so pass the configured badge URL
    // straight through for the renderer to fetch on demand.
    let renderer = SportMatrix::new_async()
        .await
        .map_err(|e| format!("sport fonts: {e}"))?
        .with_offseason_days(offseason_display_days, Some(team_logo.url.clone()));
    Ok(module_with_ttl(collector, renderer, cache_ttl_secs))
}

// ──────────────────────────────────────────────────────────────────────────
// E-paper (e-ink) display
// ──────────────────────────────────────────────────────────────────────────

/// The independent e-paper display config, parsed from the top-level `eink`
/// block. The e-ink screen shows its **own** content — its `modules` are a
/// full, separate [`RegistryConfig`] (same section shapes and the same
/// collectors as the LED display, chosen and tuned independently).
///
/// ```yaml
/// eink:
///   enabled: true
///   model: "4in2"
///   rotation: 0
///   threshold: 128
///   modules:
///     weather: { run: true, api: nws, current_location: true }
/// ```
#[derive(Debug, Deserialize, Default)]
pub struct EinkRegistryConfig {
    /// Drive the e-paper display instead of the LED matrix. Off by default so
    /// existing configs are unchanged.
    #[serde(default)]
    pub enabled: bool,
    /// Panel model id (e.g. `"4in2"`, `"7in5_v2"`) — sets resolution + driver.
    #[serde(default = "default_eink_model")]
    pub model: String,
    /// Rotation in degrees (0/90/180/270).
    #[serde(default)]
    pub rotation: u16,
    /// Luma threshold 0–255 for the black/white cut.
    #[serde(default = "default_eink_threshold")]
    pub threshold: u8,
    /// Optional explicit width override. Set both `width` and `height` to drive
    /// a panel not in the model table (or a custom dev size); otherwise the
    /// resolution comes from `model`.
    #[serde(default)]
    pub width: Option<u32>,
    /// Optional explicit height override (see `width`).
    #[serde(default)]
    pub height: Option<u32>,
    /// Backend to drive: `"auto"` (hardware on a Pi, else terminal preview),
    /// `"terminal"` (always the dev preview), or `"hardware"`. Omit for `auto`.
    /// `OHMYOLED_EINK_MODE` overrides this at runtime.
    #[serde(default)]
    pub mode: Option<String>,
    /// Make the terminal preview mimic real hardware — play the slow
    /// full-refresh flash + dwell on every change. Dev/preview only (the
    /// hardware backend always behaves this way). `OHMYOLED_EINK_EMULATE`
    /// overrides this.
    #[serde(default)]
    pub emulate: Option<bool>,
    /// Emulated full-refresh duration in ms when `emulate` is on (default
    /// ~2500). `OHMYOLED_EINK_REFRESH_MS` overrides this.
    #[serde(default)]
    pub refresh_ms: Option<u64>,
    /// This display's own tile selection — a full registry config.
    #[serde(default)]
    pub modules: RegistryConfig,
}

fn default_eink_model() -> String {
    "7in5_v2".to_string()
}

fn default_eink_threshold() -> u8 {
    128
}

/// Optional "sleep mode" schedule. When `enabled`, the daemon blanks **both**
/// panels and pauses **all** API polling while the schedule says it's asleep.
///
/// Three schedule shapes are supported and OR'd together — it's asleep if *any*
/// of them matches the current (system local) time:
///
/// - **Cron pair** — `sleep` / `wake` crontab expressions mark the instants the
///   daemon enters and leaves sleep. Handles overnight windows naturally
///   (e.g. `sleep: "0 22 * * *"`, `wake: "0 7 * * *"`).
/// - **HH:MM window** — plain `start` / `end` clock times; wraps past midnight
///   when `start > end`.
/// - **Cron windows** — each [`SleepWindow`] fires on its `at` cron and keeps the
///   panels off for `for_mins` minutes afterwards.
///
/// All times are evaluated against the system local clock (`chrono::Local`).
///
/// ```yaml
/// sleep:
///   enabled: true
///   sleep: "0 22 * * *"   # 10:00 PM — panels off
///   wake:  "0 7 * * *"    # 7:00 AM — back on
/// ```
#[derive(Debug, Deserialize, Default)]
pub struct SleepConfig {
    /// Master switch. Off (the default) leaves every existing config unchanged.
    #[serde(default)]
    pub enabled: bool,
    /// Cron expression that ENTERS sleep (pairs with `wake`).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub sleep: Option<String>,
    /// Cron expression that WAKES (pairs with `sleep`).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub wake: Option<String>,
    /// `HH:MM` window start (pairs with `end`; wraps past midnight).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub start: Option<String>,
    /// `HH:MM` window end (pairs with `start`).
    #[serde(default, deserialize_with = "crate::serde_helpers::null_string_as_none")]
    pub end: Option<String>,
    /// Cron-anchored windows, each asleep for `for_mins` after it fires.
    #[serde(default)]
    pub windows: Vec<SleepWindow>,
}

/// One cron-anchored sleep window: asleep for `for_mins` minutes after each
/// firing of the `at` cron expression.
#[derive(Debug, Deserialize, Clone)]
pub struct SleepWindow {
    /// Crontab expression marking the start of the window.
    pub at: String,
    /// How long the window stays asleep, in minutes.
    pub for_mins: u64,
}

impl EinkRegistryConfig {
    /// Convert to the matrix crate's panel options.
    pub fn options(&self) -> ohmyoled_matrix::EinkOptions {
        // An unrecognised mode string falls back to auto rather than failing —
        // but warn so a typo isn't silently ignored.
        let mode = self.mode.as_deref().and_then(|s| {
            let parsed = ohmyoled_matrix::parse_eink_mode(s);
            if parsed.is_none() {
                tracing::warn!("eink: unknown mode '{s}', using auto (valid: auto|terminal|hardware)");
            }
            parsed
        });
        ohmyoled_matrix::EinkOptions {
            model: self.model.clone(),
            rotation: self.rotation,
            threshold: self.threshold,
            width: self.width,
            height: self.height,
            mode,
            emulate: self.emulate,
            refresh_ms: self.refresh_ms,
        }
    }
}

/// Build the active e-paper modules from the `eink.modules` config.
///
/// Mirrors [`build`] but emits `DynEinkModule`s. For the first cut only the
/// weather tile has an e-ink renderer; any other enabled section is counted
/// and reported (a follow-up ports the rest), never silently dropped.
pub async fn build_eink(cfg: &RegistryConfig, dims: (u32, u32)) -> Vec<Box<dyn DynEinkModule>> {
    let mut modules: Vec<Box<dyn DynEinkModule>> = Vec::new();

    for t in cfg.time.iter().filter(|t| t.run) {
        match build_eink_time(t, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: time loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink time: skipping module: {e}"),
        }
    }
    for w in cfg.weather.iter().filter(|w| w.run) {
        match build_eink_weather(w, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: weather loaded (provider={})", w.api.get_api());
                modules.push(m);
            }
            Err(e) => tracing::error!("eink weather: skipping module: {e}"),
        }
    }

    for s in cfg.iss.iter().filter(|s| s.run) {
        match build_eink_iss(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: iss loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink iss: skipping module: {e}"),
        }
    }
    for s in cfg.quake.iter().filter(|s| s.run) {
        match build_eink_quake(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: quake loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink quake: skipping module: {e}"),
        }
    }
    for s in cfg.aurora.iter().filter(|s| s.run) {
        match build_eink_aurora(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: aurora loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink aurora: skipping module: {e}"),
        }
    }
    for s in cfg.pihole.iter().filter(|s| s.run) {
        match build_eink_pihole(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: pihole loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink pihole: skipping module: {e}"),
        }
    }
    for s in cfg.stock.iter().filter(|s| s.run) {
        match build_eink_stock(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: stock loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink stock: skipping module: {e}"),
        }
        if s.chart {
            match build_eink_stock_chart(s, dims).await {
                Ok(m) => {
                    tracing::info!("eink registry: stock_chart loaded");
                    modules.push(m);
                }
                Err(e) => tracing::error!("eink stock_chart: skipping module: {e}"),
            }
        }
    }
    for s in cfg.flights.iter().filter(|s| s.run) {
        match build_eink_flights(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: flights loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink flights: skipping module: {e}"),
        }
    }
    for s in cfg.launch.iter().filter(|s| s.run) {
        match build_eink_launch(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: launch loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink launch: skipping module: {e}"),
        }
    }
    for s in cfg.hass.iter().filter(|s| s.run) {
        match build_eink_hass(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: hass loaded");
                modules.push(m);
            }
            Err(e) => tracing::error!("eink hass: skipping module: {e}"),
        }
    }
    for s in cfg.sport.iter().filter(|s| s.run()) {
        match build_eink_sport(s, dims).await {
            Ok(m) => {
                tracing::info!("eink registry: {} loaded", m.id());
                modules.push(m);
            }
            Err(e) => tracing::error!("eink sport: skipping module: {e}"),
        }
    }

    modules
}

/// Dispatch a `sport` entry to the right e-paper renderer by variant, mirroring
/// the LED [`build_sport`].
async fn build_eink_sport(s: &SportSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let ttl = s.cache_ttl_secs();
    let offseason_days = s.offseason_display_days();
    match s {
        SportSection::Basketball { team_logo, .. } => {
            build_eink_team_sport(SportKind::Basketball, team_logo, offseason_days, ttl, dims).await
        }
        SportSection::Baseball { team_logo, .. } => {
            build_eink_team_sport(SportKind::Baseball, team_logo, offseason_days, ttl, dims).await
        }
        SportSection::Football { team_logo, .. } => {
            build_eink_team_sport(SportKind::Football, team_logo, offseason_days, ttl, dims).await
        }
        SportSection::Hockey { team_logo, .. } => {
            build_eink_team_sport(SportKind::Hockey, team_logo, offseason_days, ttl, dims).await
        }
        SportSection::Golf { tour, .. } => {
            let collector = GolfCollector::from_espn(*tour);
            let renderer = EinkGolfMatrix::new_async(dims)
                .await
                .map_err(|e| format!("eink golf fonts: {e}"))?
                .with_tour(*tour)
                .with_offseason_days(offseason_days);
            Ok(eink_module_with_ttl(collector, renderer, ttl))
        }
        SportSection::F1 { .. } => {
            let collector = F1Collector::from_jolpica();
            let renderer = EinkF1Matrix::new_async(dims)
                .await
                .map_err(|e| format!("eink f1 fonts: {e}"))?
                .with_offseason_days(offseason_days);
            Ok(eink_module_with_ttl(collector, renderer, ttl))
        }
    }
}

async fn build_eink_team_sport(
    kind: SportKind,
    team_logo: &crate::teams::Logo,
    offseason_display_days: u64,
    cache_ttl_secs: Option<u64>,
    dims: (u32, u32),
) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = team_sport_collector(kind, team_logo);
    let renderer = EinkSportMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink sport fonts: {e}"))?
        .with_offseason_days(offseason_display_days, Some(team_logo.url.clone()));
    Ok(eink_module_with_ttl(collector, renderer, cache_ttl_secs))
}

async fn build_eink_time(t: &TimeSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let format = parse_time_format(t.time_format.as_deref());
    let renderer = EinkTimeMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink time fonts: {e}"))?
        .with_format(format);
    Ok(eink_module_with_ttl(TimeCollector::new(), renderer, t.cache_ttl_secs))
}

/// Parse the config `time_format` string into a [`TimeFormat`]. Anything
/// 24-hour-ish selects 24h; everything else (incl. omitted) defaults to 12h.
fn parse_time_format(s: Option<&str>) -> crate::matrix::time::TimeFormat {
    use crate::matrix::time::TimeFormat;
    match s.map(|s| s.trim().to_lowercase()).as_deref() {
        Some("24h") | Some("24") | Some("twentyfour") | Some("military") => TimeFormat::TwentyFour,
        _ => TimeFormat::Twelve,
    }
}

async fn build_eink_weather(w: &WeatherSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = weather_collector(w)?;
    let renderer = EinkWeatherMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink weather fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, w.cache_ttl_secs))
}

async fn build_eink_iss(s: &IssSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = iss_collector(s)?;
    let renderer = EinkIssMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink iss fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_quake(s: &QuakeSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = quake_collector(s)?;
    let renderer = EinkQuakeMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink quake fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_aurora(s: &AuroraSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = aurora_collector(s)?;
    let renderer = EinkAuroraMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink aurora fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_pihole(s: &PiholeSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = pihole_collector(s)?;
    let renderer = EinkPiholeMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink pihole fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// The e-paper stock tile shows the live price *and* today's chart, so it pulls
/// the same intraday history as the chart tile (Yahoo for equities, CoinGecko
/// for coins) — the `api_key` is unused here (Finnhub history is paid-tier).
async fn build_eink_stock(s: &StockSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = stock_history_collector(s)?;
    let renderer = EinkStockMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink stock fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_launch(s: &LaunchSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = launch_collector(s)?;
    let renderer = EinkLaunchMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink launch fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_hass(s: &HassSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = hass_collector(s)?;
    let display = hass_display(s);
    let renderer = EinkHassMatrix::new_async(display, dims)
        .await
        .map_err(|e| format!("eink hass fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_stock_chart(s: &StockSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = stock_history_collector(s)?;
    let renderer = EinkStockChartMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink stock_chart fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

async fn build_eink_flights(s: &FlightsSection, dims: (u32, u32)) -> Result<Box<dyn DynEinkModule>, String> {
    let collector = flights_collector(s)?;
    let renderer = EinkFlightsMatrix::new_async(dims)
        .await
        .map_err(|e| format!("eink flights fonts: {e}"))?;
    Ok(eink_module_with_ttl(collector, renderer, s.cache_ttl_secs))
}

/// E-paper analog of [`module_with_ttl`] — wraps a `(collector, eink renderer)`
/// pair into a boxed `DynEinkModule`, resolving the cache TTL identically.
fn eink_module_with_ttl<C, R>(
    collector: C,
    renderer: R,
    cache_ttl_secs: Option<u64>,
) -> Box<dyn DynEinkModule>
where
    C: crate::api::Collector + 'static,
    R: EinkRenderer<Data = C::Output> + 'static,
    C::Output: Send + Sync + 'static,
{
    let ttl = cache_ttl_secs
        .map(std::time::Duration::from_secs)
        .unwrap_or_else(|| collector.refresh_interval());
    Box::new(EinkModule::new(collector, renderer, ttl))
}

/// Wrap a `(collector, renderer)` pair into a boxed `DynModule`,
/// resolving the cache TTL from config (`cache_ttl_secs`) or the
/// collector's own `refresh_interval()` if unset.
///
/// - `Some(0)` ⇒ inline polling — the renderer calls `collector.poll()`
///   on every render. Always fresh; panel stalls during slow API calls.
/// - `Some(n > 0)` ⇒ background task polls every `n` seconds.
/// - `None` ⇒ background task polls at `collector.refresh_interval()`.
fn module_with_ttl<C, R>(
    collector: C,
    renderer: R,
    cache_ttl_secs: Option<u64>,
) -> Box<dyn DynModule>
where
    C: crate::api::Collector + 'static,
    R: crate::matrix::Renderer<Data = C::Output> + 'static,
    C::Output: Send + Sync + 'static,
{
    let ttl = cache_ttl_secs
        .map(std::time::Duration::from_secs)
        .unwrap_or_else(|| collector.refresh_interval());
    Box::new(Module::new(collector, renderer, ttl))
}
