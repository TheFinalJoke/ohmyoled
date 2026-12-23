//! Dual-drain tracing subscriber.
//!
//! Every event is fanned to two drains — stderr and a persistent file — that
//! share one level filter and one line format. `/var/ohmyoled/ohmyoled.log`
//! is the default sink so an installed systemd unit can `tail -F` it without
//! rebuilding the binary. A `--log-file <path>` override is honored for dev
//! environments where the default path isn't writable.
//!
//! Verbosity is driven by the `-v` count on the CLI:
//!
//! | flag    | level   |
//! |---------|---------|
//! | (none)  | `info`  |
//! | `-v`    | `debug` |
//! | `-vv+`  | `trace` |
//!
//! `RUST_LOG` is still honored on top of the CLI level for per-module overrides
//! (e.g. `RUST_LOG=oledlib::api::weather=trace`).
//!
//! `log`-crate records from dependencies (reqwest, rustls, …) are bridged into
//! tracing by `.init()` (via `tracing-log`), so they reach both drains too.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::level_filters::LevelFilter;
use tracing_log::NormalizeEvent;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{self, FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

const DEFAULT_LOG_FILE: &str = "/var/ohmyoled/ohmyoled.log";

/// Map the `-v` repeat count to a [`LevelFilter`]. Default is `INFO` so the
/// rolling log shows scheduler ticks and registry loads without needing `-v`.
pub fn level_for(verbosity: u8) -> LevelFilter {
    match verbosity {
        0 => LevelFilter::INFO,
        1 => LevelFilter::DEBUG,
        _ => LevelFilter::TRACE,
    }
}

/// Line format shared by both drains, matching the legacy env_logger layout:
/// `2024-01-01T12:00:00.000 [INFO ] target: message`.
struct LineFormat;

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        // Events bridged from the `log` crate carry their real target/level
        // in normalized metadata; native tracing events use their own.
        let normalized = event.normalized_metadata();
        let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let ts = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f");
        write!(writer, "{ts} [{:<5}] {}: ", meta.level(), meta.target())?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

fn open_log_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Initialize the global subscriber. Idempotent — calling twice in the same
/// process will panic via the underlying `set_global_default`; we only call
/// this once from `main`.
pub fn init(verbosity: u8, file_override: Option<&str>) {
    let level = level_for(verbosity);
    let path = file_override
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_LOG_FILE));

    let (file, open_err) = match open_log_file(&path) {
        Ok(f) => (Some(f), None),
        Err(e) => (None, Some(e)),
    };
    let file_active = file.is_some();

    // One filter feeds both drains so their levels can never drift apart.
    let filter = EnvFilter::builder()
        .with_default_directive(level.into())
        .from_env_lossy();

    let stderr_drain = fmt::layer()
        .event_format(LineFormat)
        .with_writer(io::stderr);

    // The `Mutex<File>` writer keeps the drain `Send`; write errors on the
    // file side are swallowed — a busted log target must never tear down the
    // panel.
    let file_drain = file.map(|f| {
        fmt::layer()
            .event_format(LineFormat)
            .with_writer(Mutex::new(f))
    });

    tracing_subscriber::registry()
        .with(filter)
        .with(stderr_drain)
        .with(file_drain)
        .init();

    if let Some(e) = open_err {
        tracing::warn!(
            "logger: file output disabled ({}): {e}. Run as root, fix perms (chmod 666 {} or chown), or pass --log-file <path>",
            path.display(),
            path.display()
        );
    } else if file_active {
        tracing::info!("logger: level={level} file={}", path.display());
    }
}
