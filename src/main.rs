mod config_io;
mod createjson;
mod filelib;
mod logger;
mod preview;
use clap::{Arg, ArgAction, Command};
use ohmyoled_matrix::{EinkDisplay, EinkMode, MatrixMode, MatrixOptions, RGBMatrix};
use oledlib::error::{log_and_exit, OhMyOledError};
use oledlib::modules::{registry, scheduler, sleep};
use oledlib::OhMyOledResult;
use std::error::Error;
use std::io::IsTerminal;

const CONFIG_CANDIDATES: &[&str] = &[
    "/etc/ohmyoled/ohmyoled.json",
    "/etc/ohmyoled/ohmyoled.yaml",
    "/etc/ohmyoled/ohmyoled.yml",
    "/etc/ohmyoled/ohmyoled.toml",
];

fn parse_config_file(file: &str) -> serde_json::Value {
    config_io::load(file).unwrap_or_else(|e| {
        println!("Failed to load {file}: {e}");
        std::process::exit(32);
    })
}

/// Map a path's extension to the wizard's `ConfigFormat`, so loading a
/// `.yaml` config defaults the format radio to YAML (saving keeps the format).
fn format_for_path(path: &str) -> Option<createjson::tui::app::ConfigFormat> {
    use createjson::tui::app::ConfigFormat;
    config_io::Format::from_path(path).map(|f| match f {
        config_io::Format::Json => ConfigFormat::Json,
        config_io::Format::Yaml => ConfigFormat::Yaml,
        config_io::Format::Toml => ConfigFormat::Toml,
    })
}

/// Swap a path's extension (used when the `-c` wizard's chosen output format
/// differs from the `-f` path's extension — the chosen format wins).
fn swap_extension(path: &str, ext: &str) -> String {
    std::path::Path::new(path)
        .with_extension(ext)
        .to_string_lossy()
        .into_owned()
}

/// Write the wizard's result, honoring the format it chose by adjusting the
/// output path's extension. Returns `false` (writing nothing) when the user
/// quit — the `{"failure": true}` sentinel. Removes the original `target_path`
/// when the format-adjusted path differs, so there's no stale duplicate.
fn finalize_wizard_config(
    target_path: &str,
    result: (
        serde_json::Value,
        Option<createjson::tui::app::ConfigFormat>,
    ),
) -> bool {
    let (value, fmt) = result;
    if value
        .get("failure")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return false;
    }
    let out_path = match fmt {
        Some(f) => swap_extension(target_path, f.ext()),
        None => target_path.to_string(),
    };
    if filelib::check_if_exists(target_path) {
        let _ = std::fs::remove_file(target_path);
    }
    ensure_config_dir(&out_path);
    config_io::write(&out_path, &value).expect("write failed");
    println!("Wrote config to {out_path}");
    true
}

/// Resolve the default config path, preferring an existing file across
/// known formats so the user can keep their config in their format of choice
/// without passing `-f` every time.
fn default_config_path() -> OhMyOledResult<String> {
    for c in CONFIG_CANDIDATES {
        if filelib::check_if_exists(c) {
            return Ok(c.to_string());
        }
    }
    Err(OhMyOledError::FileFailure("File Not Found".to_string()))
}

/// Deserialize a top-level config section via `serde_path_to_error` (so a bad
/// value reports the JSON path that broke, e.g. `stock[2].api: unknown
/// variant 'coingecko'`), exiting with `code` and a labeled message on
/// failure.
fn deserialize_section_or_exit<T: serde::de::DeserializeOwned>(
    configuration: serde_json::Value,
    label: &str,
    code: i32,
) -> T {
    serde_path_to_error::deserialize(configuration).unwrap_or_else(|e| {
        println!(
            "Failed to deserialize {label} at {}: {}",
            e.path(),
            e.inner()
        );
        std::process::exit(code);
    })
}

fn ensure_config_dir(path: &str) {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).expect("Can not create config directory");
    }
}

/// Build an `RGBMatrix` from the workspace `MatrixOptions` JSON section.
fn build_matrix(cfg: &createjson::MatrixOptions, dev: bool) -> RGBMatrix {
    let opts = MatrixOptions {
        cols: 64,
        rows: 32,
        chain_length: cfg.chain_length.max(1) as u32,
        parallel: cfg.parallel.max(1) as u32,
        gpio_slowdown: cfg.oled_slowdown.max(0) as u32,
        brightness: cfg.brightness.max(0) as u32,
        hardware_mapping: cfg.hardware_mapping.clone(),
    };
    if dev {
        RGBMatrix::test(opts)
    } else {
        RGBMatrix::new(opts)
    }
}

/// Build an `EinkDisplay` from the parsed `eink` config block. Like
/// `build_matrix`, `dev` forces the terminal (hardware-free) backend.
fn build_eink_display(cfg: &registry::EinkRegistryConfig, dev: bool) -> EinkDisplay {
    let opts = cfg.options();
    if dev {
        EinkDisplay::test(opts)
    } else {
        EinkDisplay::new(opts)
    }
}

// Async-signal-safe SIGINT/SIGTERM handler.
// Writes a message via raw libc::write, then sets the shutdown flag. When an
// e-ink panel is live, returns so the e-ink scheduler can blank the panel on
// its own thread before exiting (e-paper retains its last image after
// power-off — the LED panel doesn't, so it has no such need). Otherwise calls
// libc::_exit to bypass the tokio runtime's shutdown path so in-flight HTTP
// fetches don't panic.
extern "C" fn signal_handler(sig: std::os::raw::c_int) {
    use std::sync::atomic::Ordering;
    unsafe {
        let msg: &[u8] = if sig == libc::SIGTERM {
            b"\nTerminating\n"
        } else {
            b"\nInterrupted\n"
        };
        libc::write(libc::STDERR_FILENO, msg.as_ptr() as *const _, msg.len());
    }
    scheduler::SHUTDOWN.store(true, Ordering::SeqCst);
    // Defer to the e-ink scheduler's clear-and-exit when a panel is active; it
    // owns the display and runs the (slow) SPI clear off the signal handler.
    if scheduler::EINK_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let code = if sig == libc::SIGTERM { 143 } else { 130 };
    unsafe { libc::_exit(code) };
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGINT,
            signal_handler as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            signal_handler as *const () as libc::sighandler_t,
        );
    }
}

#[derive(serde::Deserialize)]
struct ParsedConfig {
    /// LED-panel geometry. Optional: an eink-only config doesn't need it (the
    /// defaults are used and the LED matrix isn't built unless it has tiles).
    #[serde(default)]
    matrix_options: createjson::MatrixOptions,
}

/// Pulls just the top-level `eink` block out of the config. Separate pass so
/// the LED `RegistryConfig` and `ParsedConfig` stay untouched and existing
/// configs (no `eink` key) parse to the disabled default.
#[derive(serde::Deserialize, Default)]
struct EinkTopConfig {
    #[serde(default)]
    eink: registry::EinkRegistryConfig,
}

/// Pulls just the top-level `sleep` block out of the config (same separate-pass
/// pattern as [`EinkTopConfig`]). Configs without a `sleep` key parse to the
/// disabled default, so sleep mode is fully opt-in.
#[derive(serde::Deserialize, Default)]
struct SleepTopConfig {
    #[serde(default)]
    sleep: registry::SleepConfig,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let cmd = Command::new("ohmyoled").version(env!("CARGO_PKG_VERSION"));
    let args_vec = vec![
        Arg::new("create_config")
            .short('c')
            .long("create_config")
            .alias("create_json")
            .help("Interactively builds a new config file (format chosen by --config extension)")
            .action(ArgAction::SetTrue),
        Arg::new("init_config")
            .long("init-config")
            .alias("init_config")
            .help("Write a non-interactive starter config to PATH (json/yaml/toml — format from extension)")
            .value_name("PATH"),
        Arg::new("json_file")
            .short('f')
            .long("config")
            .alias("json_file")
            .help("Path to config file (json/yaml/toml — format chosen by extension)"),
        Arg::new("dev_mode")
            .long("dev")
            .help("creates a dev enviornment")
            .action(ArgAction::SetTrue),
        Arg::new("preview")
            .long("preview")
            .help("Render a single screen with built-in fake data and loop forever (no config or network). Names: time, weather, stock, stock_chart, sport, golf, f1, iss, quake, aurora, flights, launch, hass, pihole. Prefix with 'eink' for the e-paper display, e.g. 'eink:weather'")
            .value_name("NAME"),
        Arg::new("verbose")
            .short('v')
            .long("verbose")
            .help("Increase log verbosity above the info default: -v debug, -vv+ trace")
            .action(ArgAction::Count),
        Arg::new("log_file")
            .long("log-file")
            .help("Override log file path (default /var/ohmyoled/ohmyoled.log)"),
    ];

    let cmd = cmd.args(args_vec);
    let matches = cmd.get_matches();

    let verbosity = matches.get_count("verbose");
    let log_file = matches.get_one::<String>("log_file").map(String::as_str);
    logger::init(verbosity, log_file);
    tracing::info!("ohmyoled v{} starting", env!("CARGO_PKG_VERSION"));

    // For -c/--dev, write to the path passed via -f if given; otherwise default JSON.
    let target_path = matches
        .get_one::<String>("json_file")
        .cloned()
        .unwrap_or_else(|| "/etc/ohmyoled/ohmyoled.json".to_string());

    // Preview mode — render one screen with fake data and loop. Bypasses
    // config loading entirely so it works on a fresh clone with no setup.
    if let Some(name) = matches.get_one::<String>("preview") {
        let dev = std::env::var("DEV").is_ok();
        install_signal_handlers();
        // `--preview eink` (or `eink:weather` / `eink_weather`) drives the
        // e-paper display instead of the LED matrix. Defaults to the weather
        // screen. Backend follows OHMYOLED_EINK_MODE (terminal off-Pi).
        if let Some(rest) = name.strip_prefix("eink") {
            let sub = rest.trim_start_matches([':', '_', '-']);
            let sub = if sub.is_empty() { "weather" } else { sub };
            let display = EinkDisplay::new(ohmyoled_matrix::EinkOptions::default());
            if let Err(e) = preview::run_eink(sub, display).await {
                tracing::info!("preview: {e}");
                std::process::exit(2);
            }
            return Ok(());
        }
        let matrix = build_matrix(&createjson::MatrixOptions::default(), dev);
        if let Err(e) = preview::run(name, matrix).await {
            tracing::info!("preview: {e}");
            std::process::exit(2);
        }
        return Ok(());
    }

    if matches.get_flag("dev_mode") {
        println!("Building a dev environment, replacing {target_path} with a dev config");
        let (main_json, _) = createjson::create_json(true, None, None);
        if filelib::check_if_exists(&target_path) {
            std::fs::remove_file(&target_path).expect("Can not Remove file");
        }
        ensure_config_dir(&target_path);
        config_io::write(&target_path, &main_json).expect("write failed");
        println!("Wrote dev config to {target_path}");
        return Ok(());
    }

    // Non-interactive starter config — for users who downloaded a release
    // binary and want a config template without running through the
    // interactive `-c` flow.
    if let Some(init_path) = matches.get_one::<String>("init_config") {
        if filelib::check_if_exists(init_path) {
            tracing::info!("init-config: refusing to overwrite existing file at {init_path}");
            std::process::exit(1);
        }
        let main_json = createjson::default_config();
        ensure_config_dir(init_path);
        config_io::write(init_path, &main_json).expect("write failed");
        println!("Wrote starter config to {init_path}");
        return Ok(());
    }

    if matches.get_flag("create_config") {
        // The builder is now a full-screen TUI, so it needs a real terminal.
        // Non-interactive / piped environments should use `--init-config`.
        if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
            tracing::info!(
                "`-c` opens an interactive terminal UI and needs a TTY.\n\
                 For non-interactive setups, write a starter config with \
                 `--init-config <path>` and edit it by hand."
            );
            std::process::exit(1);
        }
        // Auto-load an existing config so the wizard opens on it for editing.
        // The file's format seeds the format radio; the TUI itself is the
        // editor (toggle tiles off, or quit without saving, to "start over").
        let (existing, initial_fmt) = if filelib::check_if_exists(&target_path) {
            println!("Loading {target_path} into the editor…");
            (
                Some(parse_config_file(&target_path)),
                format_for_path(&target_path),
            )
        } else {
            (None, None)
        };
        finalize_wizard_config(
            &target_path,
            createjson::create_json(false, existing, initial_fmt),
        );
        return Ok(());
    }

    let configuration: serde_json::Value =
        if let Some(json_file) = matches.get_one::<String>("json_file") {
            tracing::info!("loading config from {json_file}");
            parse_config_file(json_file)
        } else {
            let path = default_config_path()?;
            tracing::info!("loading default config from {path}");
            parse_config_file(&path)
        };

    // `serde_path_to_error` reports the JSON path that broke (e.g.
    // `stock[2].api: unknown variant 'coingecko'`), so the user doesn't have
    // to bisect the config to find the bad section. Cost is one tiny dep,
    // well worth it.
    let parsed: ParsedConfig = deserialize_section_or_exit(configuration.clone(), "config", 33);
    let eink_top: EinkTopConfig =
        deserialize_section_or_exit(configuration.clone(), "eink config", 35);
    let sleep_top: SleepTopConfig =
        deserialize_section_or_exit(configuration.clone(), "sleep config", 36);
    let registry_cfg: registry::RegistryConfig =
        deserialize_section_or_exit(configuration, "registry config", 34);
    let dev = std::env::var("DEV").is_ok();
    install_signal_handlers();

    // Sleep mode (opt-in): seed the gate and spawn the supervisor BEFORE the
    // registries are built, so the modules' poll tasks observe the gate from
    // their first tick and don't fire a poll during a cold-start sleep window.
    if sleep_top.sleep.enabled {
        sleep::init(&sleep_top.sleep);
    }

    // The LED matrix and the e-paper display are independent outputs that can
    // run at the same time (they're separate physical panels). `eink.enabled`
    // turns the e-paper side on; the LED side runs whenever it has tiles to
    // show. Either, both, or neither may be active.
    let eink_enabled = eink_top.eink.enabled;

    // ── e-paper side (opt-in) ───────────────────────────────────────────
    let eink = if eink_enabled {
        tracing::info!(
            "eink display enabled (model={}, threshold={})",
            eink_top.eink.model,
            eink_top.eink.threshold
        );
        let display = build_eink_display(&eink_top.eink, dev);
        let dims = (display.width(), display.height());
        let modules = registry::build_eink(&eink_top.eink.modules, dims).await;
        tracing::info!("eink registry built: {} module(s) active", modules.len());
        Some((display, modules))
    } else {
        None
    };

    // ── LED side (default) ──────────────────────────────────────────────
    let led_modules = registry::build(&registry_cfg).await;
    tracing::info!("LED registry built: {} module(s) active", led_modules.len());
    // Drive the LED panel when it has work, or when eink isn't taking over (so
    // a bare config still behaves as before). When eink is the only thing with
    // tiles, skip the LED path so we don't spin an idle loop — and, in dev
    // mode, so it doesn't clobber the eink terminal output.
    let run_led = !led_modules.is_empty() || !eink_enabled;
    let matrix = if run_led {
        tracing::debug!(
            "matrix configured: chain={} parallel={} brightness={} slowdown={} mapping={}",
            parsed.matrix_options.chain_length,
            parsed.matrix_options.parallel,
            parsed.matrix_options.brightness,
            parsed.matrix_options.oled_slowdown,
            parsed.matrix_options.hardware_mapping,
        );
        Some(build_matrix(&parsed.matrix_options, dev))
    } else {
        None
    };

    // Both outputs at once is supported. The one real conflict is when *both*
    // resolve to their terminal/test backend: they'd share this single stdout
    // and interleave into unreadable noise. Flag it rather than silently
    // mangling the preview — on real hardware they drive separate panels.
    if let (Some((display, _)), Some(m)) = (eink.as_ref(), matrix.as_ref()) {
        if display.mode == EinkMode::Terminal && m.mode == MatrixMode::Test {
            tracing::warn!(
                "both LED matrix (test) and e-paper (terminal) are active and share this terminal — \
                 their output will interleave. On hardware they drive separate panels; to preview \
                 just one, disable the other (eink.enabled / remove LED tiles)."
            );
        } else {
            tracing::info!("driving LED matrix and e-paper display concurrently");
        }
    }

    // ── dispatch ────────────────────────────────────────────────────────
    match (eink, matrix) {
        // Both panels: run the two schedulers concurrently and exit if either
        // returns (both normally loop forever).
        (Some((display, emods)), Some(m)) => {
            let (er, lr) = tokio::join!(
                scheduler::run_eink(display, emods),
                scheduler::run(m, led_modules)
            );
            if let Err(e) = er {
                tracing::error!("eink scheduler: {e}");
            }
            if let Err(e) = lr {
                tracing::error!("scheduler: {e}");
            }
            log_and_exit().exit_code(1).call();
        }
        // e-paper only.
        (Some((display, emods)), None) => {
            if let Err(e) = scheduler::run_eink(display, emods).await {
                tracing::info!("eink scheduler: {e}");
                log_and_exit().oh_error(&e).exit_code(1).call();
            }
        }
        // LED only (the default path).
        (None, Some(m)) => {
            if let Err(e) = scheduler::run(m, led_modules).await {
                tracing::info!("scheduler: {e}");
                log_and_exit().oh_error(&e).exit_code(1).call();
            }
        }
        // eink disabled forces run_led=true, so this is unreachable; handle it
        // defensively rather than panicking.
        (None, None) => tracing::warn!("no display active; nothing to run"),
    }
    Ok(())
}
