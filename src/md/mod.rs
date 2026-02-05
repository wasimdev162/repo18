pub mod bybit_ws;
pub mod orderbook;
pub mod replay;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{broadcast, mpsc, Mutex};
use tokio_util::sync::CancellationToken;

use crate::config::{Config, Mode};
use crate::md::bybit_ws::BybitWsSource;
use crate::md::orderbook::{MarketDataEvent, MarketSnapshot, MarketState};
use crate::md::replay::ReplayMarketDataSource;

pub use orderbook::{Level, Side, Trade};

#[async_trait]
pub trait MarketDataSource: Send + Sync {
    async fn run(
        self: Box<Self>,
        tx: mpsc::Sender<MarketDataEvent>,
        shutdown: CancellationToken,
    ) -> anyhow::Result<()>;
}

pub struct MarketDataHandle {
    pub snapshot_rx: broadcast::Receiver<MarketSnapshot>,
    pub state: Arc<Mutex<MarketState>>,
    pub tasks: Vec<tokio::task::JoinHandle<()>>,
}

pub async fn start_market_data(
    config: &Config,
    run_id: &str,
    shutdown: CancellationToken,
) -> anyhow::Result<MarketDataHandle> {
    let state = Arc::new(Mutex::new(MarketState::new(
        config.book_depth,
        2_000,
        config.stuffing_window_ms as i64,
    )));
    let (event_tx, mut event_rx) = mpsc::channel::<MarketDataEvent>(2_000);
    let (snapshot_tx, snapshot_rx) = broadcast::channel(256);

    let source: Box<dyn MarketDataSource> = match config.mode {
        Mode::Live => Box::new(BybitWsSource::new(
            &config.ws_public_url,
            config.instrument,
            &config.symbol_exchange,
        )),
        Mode::Replay => {
            let path = config
                .replay_file
                .clone()
                .ok_or_else(|| anyhow::anyhow!("replay mode requires --replay-file"))?;
            Box::new(ReplayMarketDataSource::new(path))
        }
    };

    let shutdown_source = shutdown.clone();
    let source_task = tokio::spawn(async move {
        if let Err(err) = source.run(event_tx, shutdown_source).await {
            tracing::error!(event = "MARKET_DATA_ERROR", error = %err);
        }
    });

    let state_updates = state.clone();
    let update_task = tokio::spawn(async move {
        while let Some(event) = event_rx.recv().await {
            let mut state = state_updates.lock().await;
            state.apply_event(event);
        }
    });

    let state_snapshots = state.clone();
    let snapshot_interval = Duration::from_millis(config.snapshot_interval_ms);
    let run_id = run_id.to_string();
    let shutdown_snapshots = shutdown.clone();
    let snapshot_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(snapshot_interval);
        loop {
            tokio::select! {
                _ = shutdown_snapshots.cancelled() => break,
                _ = interval.tick() => {
                    let snapshot = {
                        let state = state_snapshots.lock().await;
                        state.snapshot()
                    };

                    tracing::info!(
                        event = "MARKET_SNAPSHOT",
                        run_id = %run_id,
                        ts = snapshot.ts,
                        best_bid = snapshot.best_bid.as_ref().map(|lvl| lvl.price),
                        best_ask = snapshot.best_ask.as_ref().map(|lvl| lvl.price),
                        mid = snapshot.mid,
                        spread = snapshot.spread,
                        bids = ?snapshot.bids,
                        asks = ?snapshot.asks,
                        last_trade = ?snapshot.last_trade,
                        book_updates_last_sec = snapshot.book_updates_last_sec
                    );

                    let _ = snapshot_tx.send(snapshot);
                }
            }
        }
    });

    Ok(MarketDataHandle {
        snapshot_rx,
        state,
        tasks: vec![source_task, update_task, snapshot_task],
    })
}
