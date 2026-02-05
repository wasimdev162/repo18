use std::path::{Path, PathBuf};
use std::{env, fmt};

use clap::{Parser, ValueEnum};
use dotenvy::dotenv;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Live,
    Replay,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mode::Live => write!(f, "live"),
            Mode::Replay => write!(f, "replay"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Instrument {
    Spot,
    Perp,
    Option,
}

impl fmt::Display for Instrument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Instrument::Spot => write!(f, "spot"),
            Instrument::Perp => write!(f, "perp"),
            Instrument::Option => write!(f, "option"),
        }
    }
}

#[derive(Parser, Debug)]
#[command(name = "bybit-hft-execution")]
#[command(about = "Bybit testnet HFT execution system", long_about = None)]
struct Cli {
    #[arg(long, default_value = "live")]
    mode: Mode,

    #[arg(long, default_value = "spot")]
    instrument: Instrument,

    #[arg(long, default_value = "USDC/USDT")]
    symbol: String,

    #[arg(long, default_value_t = 60)]
    run_seconds: u64,

    #[arg(long, default_value_t = 250)]
    snapshot_interval_ms: u64,

    #[arg(long, default_value_t = 200)]
    decision_interval_ms: u64,

    #[arg(long, default_value_t = 250)]
    metrics_interval_ms: u64,

    #[arg(long)]
    report: bool,

    #[arg(long)]
    replay_file: Option<PathBuf>,

    #[arg(long, default_value_t = 50)]
    book_depth: usize,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub api_key: String,
    pub api_secret: String,
    pub testnet: bool,
    pub rest_url: String,
    pub ws_public_url: String,
    pub ws_private_url: String,
    pub mode: Mode,
    pub instrument: Instrument,
    pub symbol: String,
    pub symbol_exchange: String,
    pub run_seconds: u64,
    pub snapshot_interval_ms: u64,
    pub decision_interval_ms: u64,
    pub metrics_interval_ms: u64,
    pub report: bool,
    pub replay_file: Option<PathBuf>,
    pub book_depth: usize,
    pub log_dir: PathBuf,
    pub cancel_on_exit: bool,
    pub max_order_qty: Option<f64>,
    pub max_notional: Option<f64>,
    pub order_qty: f64,
    pub obi_levels: usize,
    pub tfi_window_ms: u64,
    pub vol_window_ms: u64,
    pub stuffing_window_ms: u64,
    pub iceberg_size_threshold: f64,
    pub iceberg_min_updates: u64,
    pub decision_spread_bps_max: f64,
    pub decision_tfi_toxic: f64,
    pub decision_stale_ms: u64,
}

impl Config {
    pub fn from_env_and_cli() -> anyhow::Result<Self> {
        dotenv().ok();
        let cli = Cli::parse();

        let testnet = env_bool("BYBIT_TESTNET", true);
        let rest_url = env_string(
            "BYBIT_REST_URL",
            if testnet {
                "https://api-testnet.bybit.com"
            } else {
                "https://api.bybit.com"
            },
        );
        let ws_public_url = env_string(
            "BYBIT_WS_PUBLIC_URL",
            if testnet {
                "wss://stream-testnet.bybit.com/v5/public"
            } else {
                "wss://stream.bybit.com/v5/public"
            },
        );
        let ws_private_url = env_string(
            "BYBIT_WS_PRIVATE_URL",
            if testnet {
                "wss://stream-testnet.bybit.com/v5/private"
            } else {
                "wss://stream.bybit.com/v5/private"
            },
        );

        let api_key = env::var("BYBIT_API_KEY").unwrap_or_default();
        let api_secret = env::var("BYBIT_API_SECRET").unwrap_or_default();

        let symbol_exchange = map_symbol(cli.instrument, &cli.symbol);

        Ok(Self {
            api_key,
            api_secret,
            testnet,
            rest_url,
            ws_public_url,
            ws_private_url,
            mode: cli.mode,
            instrument: cli.instrument,
            symbol: cli.symbol,
            symbol_exchange,
            run_seconds: cli.run_seconds,
            snapshot_interval_ms: cli.snapshot_interval_ms,
            decision_interval_ms: cli.decision_interval_ms,
            metrics_interval_ms: cli.metrics_interval_ms,
            report: cli.report,
            replay_file: cli.replay_file,
            book_depth: cli.book_depth,
            log_dir: PathBuf::from("./logs"),
            cancel_on_exit: true,
            max_order_qty: env_float("MAX_ORDER_QTY"),
            max_notional: env_float("MAX_NOTIONAL"),
            order_qty: env_float("ORDER_QTY").unwrap_or(1.0),
            obi_levels: 5,
            tfi_window_ms: 3_000,
            vol_window_ms: 5_000,
            stuffing_window_ms: 1_000,
            iceberg_size_threshold: 1_000.0,
            iceberg_min_updates: 5,
            decision_spread_bps_max: 5.0,
            decision_tfi_toxic: 0.6,
            decision_stale_ms: 2_000,
        })
    }

    pub fn replay_path(&self) -> Option<&Path> {
        self.replay_file.as_deref()
    }

    pub fn default_for_tests() -> Self {
        let symbol = "USDC/USDT".to_string();
        let instrument = Instrument::Spot;
        Self {
            api_key: String::new(),
            api_secret: String::new(),
            testnet: true,
            rest_url: "https://api-testnet.bybit.com".to_string(),
            ws_public_url: "wss://stream-testnet.bybit.com/v5/public".to_string(),
            ws_private_url: "wss://stream-testnet.bybit.com/v5/private".to_string(),
            mode: Mode::Replay,
            instrument,
            symbol: symbol.clone(),
            symbol_exchange: map_symbol(instrument, &symbol),
            run_seconds: 1,
            snapshot_interval_ms: 250,
            decision_interval_ms: 200,
            metrics_interval_ms: 250,
            report: false,
            replay_file: None,
            book_depth: 5,
            log_dir: PathBuf::from("./logs"),
            cancel_on_exit: true,
            max_order_qty: None,
            max_notional: None,
            order_qty: 1.0,
            obi_levels: 5,
            tfi_window_ms: 3_000,
            vol_window_ms: 5_000,
            stuffing_window_ms: 1_000,
            iceberg_size_threshold: 1_000.0,
            iceberg_min_updates: 5,
            decision_spread_bps_max: 5.0,
            decision_tfi_toxic: 0.6,
            decision_stale_ms: 2_000,
        }
    }
}

fn env_string(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_bool(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(val) => matches!(val.to_lowercase().as_str(), "1" | "true" | "yes"),
        Err(_) => default,
    }
}

fn env_float(key: &str) -> Option<f64> {
    env::var(key).ok().and_then(|val| val.parse::<f64>().ok())
}

fn map_symbol(instrument: Instrument, symbol: &str) -> String {
    let cleaned = symbol.replace('/', "");
    match instrument {
        Instrument::Perp if cleaned.eq_ignore_ascii_case("USDCUSDT") => {
            "BTCUSDT".to_string()
        }
        _ => cleaned,
    }
}
