use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::exec::ExecutionEngine;
use crate::exchange::bybit::BybitExchange;
use crate::exchange::mock::MockExchange;
use crate::exchange::Exchange;
use crate::md::start_market_data;
use crate::signals::SignalEngine;
use crate::strat::{DecisionAction, DecisionEngine};

pub async fn run(config: Config, run_id: String) -> anyhow::Result<()> {
    tracing::info!(
        event = "CONFIG_LOADED",
        run_id = %run_id,
        mode = %config.mode,
        instrument = %config.instrument,
        symbol = %config.symbol,
        symbol_exchange = %config.symbol_exchange,
        run_seconds = config.run_seconds,
        report = config.report
    );

    let shutdown = CancellationToken::new();
    let md_handle = start_market_data(&config, &run_id, shutdown.clone()).await?;

    let exchange: Arc<dyn Exchange> = match config.mode {
        crate::config::Mode::Live => Arc::new(BybitExchange::new(&config)),
        crate::config::Mode::Replay => Arc::new(MockExchange::new()),
    };
    let exec_engine = ExecutionEngine::new(
        exchange,
        config.symbol_exchange.clone(),
        run_id.clone(),
    );

    let mut snapshot_rx = md_handle.snapshot_rx;
    let shutdown_strategy = shutdown.clone();
    let decision_interval = Duration::from_millis(config.decision_interval_ms);
    let mut signal_engine = SignalEngine::new(&config);
    let decision_engine = DecisionEngine::new(&config);
    let exec_clone = exec_engine.clone();
    let run_id_clone = run_id.clone();
    let strategy_task = tokio::spawn(async move {
        let mut latest_snapshot = None;
        let mut latest_signals = None;
        let mut tick = tokio::time::interval(decision_interval);
        loop {
            tokio::select! {
                _ = shutdown_strategy.cancelled() => break,
                snapshot = snapshot_rx.recv() => {
                    if let Ok(snapshot) = snapshot {
                        let signals = signal_engine.on_snapshot(&snapshot);
                        latest_snapshot = Some(snapshot);
                        latest_signals = Some(signals);
                    }
                }
                _ = tick.tick() => {
                    if let (Some(snapshot), Some(signals)) = (latest_snapshot.as_ref(), latest_signals.as_ref()) {
                        let open_order = exec_clone.get_open_order().await;
                        let decision = decision_engine.decide(snapshot, signals, open_order.as_ref());

                        tracing::info!(
                            event = "DECISION",
                            run_id = %run_id_clone,
                            action = ?decision.action,
                            side = decision.side.map(|side| side.to_string()),
                            price = decision.price,
                            qty = decision.qty,
                            reason = %decision.reason,
                            spread_bps = signals.spread_bps,
                            obi = signals.obi,
                            microprice = signals.microprice,
                            tfi = signals.tfi,
                            volatility = signals.volatility,
                            stuffing_score = signals.stuffing_score,
                            iceberg_score = signals.iceberg_score
                        );

                        match decision.action {
                            DecisionAction::PostMaker => {
                                if let (Some(side), Some(price), Some(qty)) = (decision.side, decision.price, decision.qty) {
                                    let _ = exec_clone.place_limit(side, price, qty, true).await;
                                }
                            }
                            DecisionAction::Replace => {
                                if let Some(order) = open_order {
                                    let _ = exec_clone.replace_order(&order.client_order_id, decision.price, decision.qty).await;
                                }
                            }
                            DecisionAction::Cancel => {
                                if let Some(order) = open_order {
                                    let _ = exec_clone.cancel_order(Some(&order.client_order_id), order.order_id.as_deref()).await;
                                }
                            }
                            DecisionAction::CrossTaker => {
                                if let (Some(side), Some(price), Some(qty)) = (decision.side, decision.price, decision.qty) {
                                    let _ = exec_clone.place_limit(side, price, qty, false).await;
                                }
                            }
                            DecisionAction::Hold => {}
                        }
                    }
                }
            }
        }
    });

    let run_duration = Duration::from_secs(config.run_seconds);
    if run_duration.as_secs() > 0 {
        tokio::select! {
            _ = tokio::time::sleep(run_duration) => {},
            _ = tokio::signal::ctrl_c() => {
                tracing::info!(event = "SHUTDOWN_SIGNAL", run_id = %run_id);
            }
        }
    }

    shutdown.cancel();

    for task in md_handle.tasks {
        let _ = task.await;
    }
    let _ = strategy_task.await;

    Ok(())
}
